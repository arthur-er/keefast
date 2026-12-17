//! Pairing requests' HTTP side (ADR 0016 "Narrow by default"): where `keefast-agent connect`, on
//! a machine with no token yet, asks a Headless host for an Agent pairing, waits for an Approver
//! to answer, and takes the token; and where an Approver answers. [`crate::pairing_request`]
//! holds the rules.
//!
//! - `POST /connect/requests` asks, with no token: the tool, a name, and the SHA-256 of a
//!   verifier only the requester knows. `201` with the request's id and the code to show; `400`
//!   for a request keefast can't read or a tool that can't reach a Headless host, `429` when too
//!   many wait, `503` while the Vault is locked or with no Approver online.
//! - `POST /connect/requests/<id>/wait` with the verifier waits up to twenty seconds for the
//!   answer: `200` with `{"state": "waiting" | "approved" | "denied" | "expired"}`, the token with
//!   `approved`, once; `404` for anything else, a wrong verifier included.
//! - `POST /connect/requests/<id>/undo` with the verifier revokes the pairing just handed over,
//!   when its requester couldn't write the tool's config: `204`, or `404`.
//! - `POST /approver/pairing-requests/<id>`, with a paired Approver's token, answers the request:
//!   `204`, `409` once it is answered or expired, `422` naming a Group the Vault hasn't, `503`
//!   while locked.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde::Deserialize;
use zeroize::Zeroizing;

use crate::host::{HeadlessHost, PairingAnswerError};
use crate::pairing_request::{
    APPROVER_PAIRING_REQUESTS_PATH, LONGEST_WAIT, PAIRING_REQUESTS_PATH, PairingRequestAnswer,
    PairingRequestAsk, PairingRequestError, PairingRequestState,
};
use crate::serve::{Peer, bearer, refusal, unauthorized_approver};

/// The routes of pairing requests, and Approvers' answers to them.
pub(crate) fn router(host: Arc<HeadlessHost>) -> Router {
    Router::new()
        .route(PAIRING_REQUESTS_PATH, post(ask))
        .route(&format!("{PAIRING_REQUESTS_PATH}/{{id}}/wait"), post(wait))
        .route(&format!("{PAIRING_REQUESTS_PATH}/{{id}}/undo"), post(undo))
        .route(
            &format!("{APPROVER_PAIRING_REQUESTS_PATH}/{{id}}"),
            post(answer),
        )
        .with_state(host)
}

/// What a requester proves it is the one that asked with.
#[derive(Deserialize)]
struct Verifier {
    verifier: Zeroizing<String>,
}

fn json(status: StatusCode, body: String) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

async fn ask(
    State(host): State<Arc<HeadlessHost>>,
    peer: Option<axum::Extension<Peer>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Ok(ask) = serde_json::from_slice::<PairingRequestAsk>(&body) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "keefast expected {\"tool\", \"name\", \"challenge\"}".to_owned(),
        );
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
        Err(error) => refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            error.to_string(),
        ),
    }
}

async fn wait(
    State(host): State<Arc<HeadlessHost>>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(Verifier { verifier }) = serde_json::from_slice(&body) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "keefast expected {\"verifier\"}".to_owned(),
        );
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
    json(status, body.to_string())
}

async fn undo(
    State(host): State<Arc<HeadlessHost>>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(Verifier { verifier }) = serde_json::from_slice(&body) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "keefast expected {\"verifier\"}".to_owned(),
        );
    };
    let undone = tokio::task::spawn_blocking(move || host.undo_pairing_request(&id, &verifier))
        .await
        .unwrap_or(false);
    if undone {
        StatusCode::NO_CONTENT.into_response()
    } else {
        refusal(
            StatusCode::NOT_FOUND,
            "gone",
            "keefast has no pairing to revoke for that request".to_owned(),
        )
    }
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
            "keefast expected {\"approve\": bool, \"name\", \"scope\", \"unattended\", \"shells\"}"
                .to_owned(),
        );
    };
    let answered =
        tokio::task::spawn_blocking(move || host.answer_pairing_request(&id, &approver, &answer))
            .await;
    let error = match answered {
        Ok(Ok(_)) => return StatusCode::NO_CONTENT.into_response(),
        Ok(Err(error)) => error,
        Err(error) => {
            return refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                error.to_string(),
            );
        }
    };
    let (status, kind) = match &error {
        PairingAnswerError::Gone => (StatusCode::CONFLICT, "gone"),
        PairingAnswerError::Locked => (StatusCode::SERVICE_UNAVAILABLE, "locked"),
        PairingAnswerError::Pairing(_) | PairingAnswerError::NoGroup(_) => {
            (StatusCode::UNPROCESSABLE_ENTITY, "pairing")
        }
        PairingAnswerError::Save(_) => (StatusCode::INTERNAL_SERVER_ERROR, "save"),
    };
    refusal(status, kind, error.to_string())
}
