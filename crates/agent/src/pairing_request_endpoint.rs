//! Pairing requests' HTTP side (ADR 0016 "Narrow by default"): where `keefast-agent connect`, on
//! a machine with no token yet, asks a Headless host for an Agent pairing, waits for an Approver
//! to answer, takes the token and confirms it wrote it; and where an Approver answers.
//! [`crate::pairing_request`] holds the rules. A host started without pairing requests has none
//! of these routes.
//!
//! The requester's routes take no token, so they take little else: a JSON body
//! (`Content-Type: application/json`, which a web page can't send to another site without asking
//! first) of at most [`MAX_REQUEST_BYTES`], and no `Origin` header, which a browser sends with
//! every POST, so that no web page asks, a page on a rebound name included; and their answers
//! never repeat what was sent.
//!
//! - `POST /connect/requests` asks: the tool, a name, and the SHA-256 of a verifier only the
//!   requester knows. `201` with the request's id and the code to show; `400` for a request
//!   keefast can't read or a tool that can't reach a Headless host, `413` for a body too large,
//!   `415` for one that isn't JSON, `429` when too many wait, `503` while the Vault is locked or
//!   with no Approver online.
//! - `POST /connect/requests/<id>/wait` with the verifier waits up to twenty seconds for the
//!   answer: `200` with `{"state": "waiting" | "approved" | "denied" | "expired"}`, a token with
//!   `approved`, once; `404` for anything else, a wrong verifier included.
//! - `POST /connect/requests/<id>/confirm` with the verifier and the token, once the tool's
//!   config holds it, makes the pairing: `200` with its name, the same when repeated; `404` when there is
//!   no token waiting to be confirmed, `409` while another confirmation makes it, `422` when a
//!   Group chosen is gone, `503` while locked, `500` when it couldn't be saved.
//! - `POST /approver/pairing-requests/<id>`, with a paired Approver's token, answers the request;
//!   approving takes the code its requester printed: `204`, `422` `wrong_code` for any other code
//!   (none included), `409` `denied` when that wrong code was one too many and denied the request,
//!   `409` once it is answered or expired, `422` naming a Group the Vault hasn't, `503` while
//!   locked.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde::Deserialize;
use zeroize::Zeroizing;

use crate::host::{HeadlessHost, PairingAnswerError, PairingConfirmError};
use crate::pairing_request::{
    APPROVER_PAIRING_REQUESTS_PATH, LONGEST_WAIT, MAX_REQUEST_BYTES, PAIRING_REQUESTS_PATH,
    PairingConfirmation, PairingRequestAnswer, PairingRequestAsk, PairingRequestError,
    PairingRequestState,
};
use crate::serve::{Peer, bearer, refusal, unauthorized_approver};

/// The routes of pairing requests, and Approvers' answers to them.
pub(crate) fn router(host: Arc<HeadlessHost>) -> Router {
    let requesters = Router::new()
        .route(PAIRING_REQUESTS_PATH, post(ask))
        .route(&format!("{PAIRING_REQUESTS_PATH}/{{id}}/wait"), post(wait))
        .route(
            &format!("{PAIRING_REQUESTS_PATH}/{{id}}/confirm"),
            post(confirm),
        )
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES))
        .layer(axum::middleware::from_fn(not_from_a_page))
        .with_state(Arc::clone(&host));
    Router::new()
        .route(
            &format!("{APPROVER_PAIRING_REQUESTS_PATH}/{{id}}"),
            post(answer),
        )
        .with_state(host)
        .merge(requesters)
}

/// Refuses a request that carries `Origin`, as a browser's POST does: a web page, perhaps
/// served under a name that resolves to this host (DNS rebinding), could otherwise ask, wait and
/// confirm from the user's own machine, with no token to stop it. `keefast-agent connect` and the
/// desktop send none.
async fn not_from_a_page(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if request.headers().contains_key(header::ORIGIN) {
        return refusal(
            StatusCode::FORBIDDEN,
            "forbidden",
            "keefast takes pairing requests from keefast-agent connect, not from web pages"
                .to_owned(),
        );
    }
    next.run(request).await
}

/// What a requester proves it is the one that asked with.
#[derive(Deserialize)]
struct Verifier {
    verifier: Zeroizing<String>,
}

fn json(status: StatusCode, body: impl Into<axum::body::Body>) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body.into(),
    )
        .into_response()
}

/// A response body that may hold a token: wiped once the response is sent, with no copy made.
struct SecretBody(Zeroizing<String>);

impl AsRef<[u8]> for SecretBody {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

/// The refusal of a requester's body that isn't JSON, or isn't what keefast expected.
fn unreadable(headers: &HeaderMap, expected: &str) -> Response {
    if sent_as_json(headers) {
        refusal(
            StatusCode::BAD_REQUEST,
            "bad_request",
            format!("keefast expected {expected}"),
        )
    } else {
        refusal(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "bad_request",
            "keefast takes pairing requests as application/json".to_owned(),
        )
    }
}

/// `body` as a `T`, if it was sent as JSON.
fn read<T: for<'de> Deserialize<'de>>(headers: &HeaderMap, body: &[u8]) -> Option<T> {
    sent_as_json(headers)
        .then(|| serde_json::from_slice(body).ok())
        .flatten()
}

/// Whether the body was sent as `application/json`.
fn sent_as_json(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
}

async fn ask(
    State(host): State<Arc<HeadlessHost>>,
    peer: Option<axum::Extension<Peer>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(ask) = read::<PairingRequestAsk>(&headers, &body) else {
        return unreadable(&headers, "{\"tool\", \"name\", \"challenge\"}");
    };
    let source =
        peer.map(|axum::Extension(peer)| crate::oauth_endpoint::source(peer.0.ip(), &headers));
    match tokio::task::spawn_blocking(move || host.request_pairing(&ask, source)).await {
        Ok(Ok(begun)) => json(
            StatusCode::CREATED,
            serde_json::to_string(&begun).expect("a request is plain JSON"),
        ),
        Ok(Err(error)) => {
            let (status, kind) = match &error {
                PairingRequestError::Bad(_) => (StatusCode::BAD_REQUEST, "bad_request"),
                PairingRequestError::TooMany => (StatusCode::TOO_MANY_REQUESTS, "too_many"),
                PairingRequestError::Locked => (StatusCode::SERVICE_UNAVAILABLE, "locked"),
                PairingRequestError::NoApprover => (StatusCode::SERVICE_UNAVAILABLE, "no_approver"),
            };
            refusal(status, kind, error.to_string())
        }
        Err(_) => refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "keefast couldn't take the request".to_owned(),
        ),
    }
}

async fn wait(
    State(host): State<Arc<HeadlessHost>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(Verifier { verifier }) = read(&headers, &body) else {
        return unreadable(&headers, "{\"verifier\"}");
    };
    let state = tokio::task::spawn_blocking(move || {
        host.wait_pairing_request(&id, &verifier, LONGEST_WAIT)
    })
    .await
    .unwrap_or(PairingRequestState::Gone);
    let status = match state {
        PairingRequestState::Gone => StatusCode::NOT_FOUND,
        _ => StatusCode::OK,
    };
    let body = Zeroizing::new(serde_json::to_string(&state).expect("a state is plain JSON"));
    json(status, Bytes::from_owner(SecretBody(body)))
}

async fn confirm(
    State(host): State<Arc<HeadlessHost>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(confirmation) = read::<PairingConfirmation>(&headers, &body) else {
        return unreadable(&headers, "{\"verifier\", \"token\"}");
    };
    let confirmed = tokio::task::spawn_blocking(move || {
        host.confirm_pairing_request(
            &id,
            &confirmation.verifier,
            &confirmation.token,
            confirmation.replaced_hash.as_deref(),
        )
    })
    .await;
    let error = match confirmed {
        Ok(Ok(done)) => {
            return json(
                StatusCode::OK,
                serde_json::to_string(&done).expect("a pairing is plain JSON"),
            );
        }
        Ok(Err(error)) => error,
        Err(_) => {
            return refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "keefast couldn't make the pairing".to_owned(),
            );
        }
    };
    let (status, kind) = match &error {
        PairingConfirmError::Gone => (StatusCode::NOT_FOUND, "gone"),
        PairingConfirmError::Busy => (StatusCode::CONFLICT, "busy"),
        PairingConfirmError::Locked => (StatusCode::SERVICE_UNAVAILABLE, "locked"),
        PairingConfirmError::NoGroup | PairingConfirmError::Pairing(_) => {
            (StatusCode::UNPROCESSABLE_ENTITY, "pairing")
        }
        PairingConfirmError::Save(_) => (StatusCode::INTERNAL_SERVER_ERROR, "save"),
    };
    refusal(status, kind, error.to_string())
}

async fn answer(
    State(host): State<Arc<HeadlessHost>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let approver =
        bearer(&headers).and_then(|token| host.approver_credentials().approver_with_token(&token));
    let Some(approver) = approver else {
        return unauthorized_approver();
    };
    let Ok(answer) = serde_json::from_slice::<PairingRequestAnswer>(&body) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "keefast expected {\"approve\": bool, \"code\", \"name\", \"scope\", \"unattended\", \
             \"shells\"}"
                .to_owned(),
        );
    };
    let answered =
        tokio::task::spawn_blocking(move || host.answer_pairing_request(&id, &approver, &answer))
            .await;
    let error = match answered {
        Ok(Ok(())) => return StatusCode::NO_CONTENT.into_response(),
        Ok(Err(error)) => error,
        Err(_) => {
            return refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "keefast couldn't take the answer".to_owned(),
            );
        }
    };
    let (status, kind) = match &error {
        PairingAnswerError::Gone => (StatusCode::CONFLICT, "gone"),
        PairingAnswerError::Locked => (StatusCode::SERVICE_UNAVAILABLE, "locked"),
        PairingAnswerError::NoAgentGroup
        | PairingAnswerError::NoGroup(_)
        | PairingAnswerError::HiddenGroup(_) => (StatusCode::UNPROCESSABLE_ENTITY, "pairing"),
        PairingAnswerError::WrongCode => (StatusCode::UNPROCESSABLE_ENTITY, "wrong_code"),
        PairingAnswerError::TooManyWrongCodes => (StatusCode::CONFLICT, "denied"),
    };
    refusal(status, kind, error.to_string())
}
