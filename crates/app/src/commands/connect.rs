//! Connect an AI tool from the desktop app (ADR 0016 "Narrow by default"; spec #213 stories 51
//! to 59): pairs the tool with a Vault, as narrowly as the user chose, and writes its MCP config
//! so that it reaches the In-app host through `keefast-agent mcp` with the pairing's token.
//! Disconnect revokes the pairing and takes keefast out of the config. The config files are the
//! agent crate's Connect module's (`keefast_agent::connect`); this is the order of the steps and
//! what is undone when one fails.
//!
//! - **Connect pairs, then writes.** The tool's config is first checked (it can be read, and
//!   leads nowhere outside the home directory), then the pairing is made, with Standing
//!   approvals on its scope when it is Unattended, then the config is written.
//!   If the write fails, the new pairing is revoked: no pairing is left that nothing uses, and no
//!   config holds a token of a pairing that doesn't exist.
//! - **Connecting a tool again to the same Vault keeps its pairing.** When the tool's config holds
//!   the token of one of the Vault's Agent pairings, that pairing is set to what was chosen (its
//!   scope, and Standing approvals exactly as Unattended gives them, none when it is off), and
//!   the config is rewritten with the same token, so its name, its own subgroup and its
//!   remembered decisions carry on. The config is written first: if that fails, nothing changed.
//! - **Connecting it to another Vault replaces its pairing.** The new pairing is made and
//!   written, then the pairing whose token the config held before is revoked, in whichever
//!   unlocked Vault has it, so no stale pairing is left with a token nobody holds.
//! - **Disconnect revokes, then removes.** The pairing is revoked first, so its token stops
//!   working whatever happens to the file; then its `keefast` server, and its shell's token, are
//!   taken out if they still hold that pairing's token. What couldn't be taken out is reported.
//! - **A connection is known by its token.** Which pairing a tool's config belongs to is read
//!   from the token its `keefast` server holds, compared with the pairings' token hashes. keefast
//!   keeps no list of connections, and stores the token nowhere new.
//!
//! A tool Connect doesn't support gets a pairing all the same, and the config snippet to add by
//! hand, with its token, shown once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use keefast_agent::connect::{
    self, ConnectError, Home, Removal, Replaced, Shell, ShellSupport, Target, Tool,
};
use keefast_agent::installed::{AGENT_BINARY, AgentCommand, NoLastingCommand};
use keefast_agent::{
    AgentCredential, AgentSettings, AgentSettingsExt, PairingKind, StandingApproval,
    StandingApprovalsExt,
};
use keefast_workspace::Workspace;
use serde::{Deserialize, Serialize};
use specta::Type;

use super::Core;
use super::agents::AgentPairingView;
use crate::core::AppCore;
use crate::dto::{GroupId, VaultId};
use crate::error::{ApiError, ApiResult, ErrorKind};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            get_ai_tools,
            connect_ai_tool,
            disconnect_ai_tool,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// An AI tool to connect: one Connect writes the config of, or another, which gets a snippet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiTool {
    ClaudeCode,
    Codex,
    Cursor,
    VsCode,
    GeminiCli,
    ClaudeDesktop,
    /// A tool Connect doesn't write the config of.
    Other,
}

impl AiTool {
    pub(super) fn tool(self) -> Option<Tool> {
        Some(match self {
            Self::ClaudeCode => Tool::ClaudeCode,
            Self::Codex => Tool::Codex,
            Self::Cursor => Tool::Cursor,
            Self::VsCode => Tool::VsCode,
            Self::GeminiCli => Tool::GeminiCli,
            Self::ClaudeDesktop => Tool::ClaudeDesktop,
            Self::Other => return None,
        })
    }

    fn of(tool: Tool) -> Self {
        match tool {
            Tool::ClaudeCode => Self::ClaudeCode,
            Tool::Codex => Self::Codex,
            Tool::Cursor => Self::Cursor,
            Tool::VsCode => Self::VsCode,
            Tool::GeminiCli => Self::GeminiCli,
            Tool::ClaudeDesktop => Self::ClaudeDesktop,
        }
    }
}

/// What a supported tool's config holds for keefast, as seen from one Vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AiToolConnection {
    /// No `keefast` server.
    None,
    /// Connected to this Vault, through the Agent pairing `pairing`.
    #[serde(rename_all = "camelCase")]
    Here {
        pairing: String,
        pairing_name: String,
    },
    /// A `keefast` server that isn't one of this Vault's Agent pairings': `held_by` is the
    /// pairing whose token it holds, when an unlocked Vault has it, a Gateway pairing's
    /// included; `has_token` is false for one with no token, as one written by hand may be.
    #[serde(rename_all = "camelCase")]
    Elsewhere {
        held_by: Option<HeldBy>,
        has_token: bool,
    },
    /// Its config can't be read, or leads outside the home directory; `message` says which.
    Unreadable { message: String },
}

/// The pairing whose token a tool's config holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HeldBy {
    pub vault: VaultId,
    pub vault_name: String,
    pub pairing: String,
    pub pairing_name: String,
    /// A Gateway pairing, which Connect never revokes.
    pub gateway: bool,
}

/// A tool Connect supports, and whether it is connected to the Vault.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiToolView {
    pub tool: AiTool,
    pub name: String,
    /// The config file Connect writes.
    pub config_path: String,
    /// Why its shell doesn't get the token, when it doesn't.
    pub shell_not_given: Option<String>,
    pub connection: AiToolConnection,
}

/// A tool just connected.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedAiTool {
    /// The Agent pairing made for it.
    pub pairing: AgentPairingView,
    /// The config written, for a supported tool.
    pub config_path: Option<String>,
    /// For another tool, the config to add by hand, with the token: the only time it is shown.
    pub snippet: Option<String>,
    /// Where the config's link leads, when it is one: the file the token was written to.
    pub link_target: Option<String>,
    /// The backups of the files keefast changed, as they were before.
    pub backups: Vec<String>,
    /// The file its shell gets the token from, if it does.
    pub shell_file: Option<String>,
    /// What the user should know: why its shell doesn't get the token, the pairing it replaced,
    /// what the tool itself must do.
    pub notes: Vec<String>,
}

/// What Disconnect did.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DisconnectedAiTool {
    /// What was left in the tool's files, if anything: the pairing is revoked either way.
    pub left: Vec<String>,
}

pub(super) fn connect_error(error: ConnectError) -> ApiError {
    let kind = match error {
        ConnectError::Io { .. } | ConnectError::ChangedMeanwhile { .. } => ErrorKind::Io,
        ConnectError::NoHeadlessHost(_) | ConnectError::NoCommand { .. } => ErrorKind::Unavailable,
        ConnectError::Unparseable { .. }
        | ConnectError::OutsideHome { .. }
        | ConnectError::NotEditable { .. } => ErrorKind::Invalid,
    };
    let message = format!("{}.", upper_first(&error.to_string()));
    ApiError::new(kind, message)
}

fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The In-app host, as a tool's `keefast-agent mcp` reaches it: the command the app installs,
/// or for a Nix install the profile's on `PATH` (`AgentCommand::for_tools`), and its endpoint
/// only when the app was started on another than the user's usual one. With the second, why
/// no config can be written: the target's command is then the bare `keefast-agent`, for a
/// snippet.
fn in_app_host() -> ApiResult<(Target, Option<String>)> {
    let shipped = AgentCommand::for_current_user().ok_or_else(|| {
        ApiError::new(
            ErrorKind::Unavailable,
            "keefast can't find the keefast-agent command it ships with.",
        )
    })?;
    let endpoint = std::env::var_os(keefast_agent::local::ENDPOINT_ENV)
        .filter(|endpoint| !endpoint.is_empty())
        .map(PathBuf::from);
    let search = std::env::var_os("PATH");
    let (command, unwritable) = match shipped.for_tools(search.as_deref()) {
        Ok(command) => (command, None),
        Err(NoLastingCommand::OnlyInNixStore) => (
            PathBuf::from(AGENT_BINARY),
            Some(NoLastingCommand::OnlyInNixStore.to_string()),
        ),
        Err(missing) => {
            return Err(ApiError::new(
                ErrorKind::Unavailable,
                format!("{}.", upper_first(&missing.to_string())),
            ));
        }
    };
    Ok((Target::InAppHost { command, endpoint }, unwritable))
}

pub(super) fn home() -> ApiResult<Home> {
    Home::for_current_user().ok_or_else(|| {
        ApiError::new(
            ErrorKind::Unavailable,
            "keefast can't find your home directory.",
        )
    })
}

/// The Agent pairing of `vault` whose token `token` is, if any.
fn pairing_with_token(
    workspace: &Workspace,
    vault: keefast_workspace::VaultId,
    token: &str,
) -> Option<(String, String)> {
    let settings = workspace.agent_settings(vault)?;
    let pairing = settings.pairing_with_token(token)?;
    (pairing.kind() == PairingKind::Agent)
        .then(|| (pairing.id().as_str().to_owned(), pairing.name().to_owned()))
}

/// The pairing, of any unlocked Vault and of either kind, whose token `token` is.
fn held_by(workspace: &Workspace, token: &str) -> Option<HeldBy> {
    workspace.readable_vaults().find_map(|open| {
        let settings = AgentSettings::of(open.vault());
        let pairing = settings.pairing_with_token(token)?;
        Some(HeldBy {
            vault: open.id().into(),
            vault_name: open.display_name(),
            pairing: pairing.id().as_str().to_owned(),
            pairing_name: pairing.name().to_owned(),
            gateway: pairing.kind() == PairingKind::Gateway,
        })
    })
}

/// Each supported tool, and whether its config connects it to `vault`.
pub fn tools(core: &AppCore, home: &Home, vault: VaultId) -> ApiResult<Vec<AiToolView>> {
    core.read(|workspace| {
        let vault = vault.resolve_open(workspace)?;
        Ok(Tool::ALL
            .into_iter()
            .map(|tool| {
                let connection = match connect::found(home, tool) {
                    Ok(None) => AiToolConnection::None,
                    Ok(Some(found)) => match found.token {
                        None => AiToolConnection::Elsewhere {
                            held_by: None,
                            has_token: false,
                        },
                        Some(token) => match held_by(workspace, &token) {
                            Some(held) if held.vault == vault.into() && !held.gateway => {
                                AiToolConnection::Here {
                                    pairing: held.pairing,
                                    pairing_name: held.pairing_name,
                                }
                            }
                            held_by => AiToolConnection::Elsewhere {
                                held_by,
                                has_token: true,
                            },
                        },
                    },
                    Err(error) => AiToolConnection::Unreadable {
                        message: connect_error(error).message,
                    },
                };
                AiToolView {
                    tool: AiTool::of(tool),
                    name: tool.name().to_owned(),
                    config_path: tool.config_path(home).display().to_string(),
                    shell_not_given: match tool.shell() {
                        ShellSupport::Given => None,
                        ShellSupport::NotGiven(reason) => Some(reason.to_owned()),
                    },
                    connection,
                }
            })
            .collect())
    })
}

/// The first of `name`, `name 2`, `name 3`… no pairing of the Vault has.
fn free_name(settings: &AgentSettings, name: &str) -> String {
    let taken = |candidate: &str| {
        settings
            .pairings()
            .iter()
            .any(|pairing| pairing.name() == candidate)
    };
    if !taken(name) {
        return name.to_owned();
    }
    (2..)
        .map(|n| format!("{name} {n}"))
        .find(|candidate| !taken(candidate))
        .expect("some number is free")
}

/// What the user chose in the Connect dialog.
pub struct Choice {
    pub tool: AiTool,
    /// The pairing's name, for another tool; a supported tool is named after itself.
    pub name: Option<String>,
    /// The Groups of its Pairing scope besides its own subgroup: none for the default, its own
    /// subgroup alone; the root Group for the Whole Vault.
    pub scope: Vec<keefast_core::GroupId>,
    /// Whether it is Unattended: a Standing approval, with no end date and the shells box
    /// unticked, on its own subgroup and the Groups of its scope, as
    /// [`keefast_agent::unattended_scope`] keeps them.
    pub unattended: bool,
}

/// Connects a tool to `vault`: see the module's notes for the order of steps.
///
/// With `unwritable`, why no config can name `target`'s command, a supported tool gets its
/// snippet as another tool does, and no file is written.
pub fn connect(
    core: &Arc<AppCore>,
    home: &Home,
    target: &Target,
    unwritable: Option<&str>,
    vault: VaultId,
    choice: Choice,
) -> ApiResult<ConnectedAiTool> {
    let named = choice.tool.tool();
    let tool = named.filter(|_| unwritable.is_none());
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    if let Some(tool) = tool {
        let found = connect::check(home, tool, target).map_err(connect_error)?;
        let token = found.and_then(|found| found.token);
        if let Some(token) = token
            && let Some((pairing, _)) =
                core.read(|workspace| pairing_with_token(workspace, vault, &token))
        {
            return reconnect(core, home, target, vault, tool, &choice, &pairing, &token);
        }
    }
    let name = match (named, &choice.name) {
        (Some(tool), _) => tool.name().to_owned(),
        (None, Some(name)) if !name.trim().is_empty() => name.trim().to_owned(),
        (None, _) => return Err(ApiError::invalid("Give this Agent a name.")),
    };
    let created = core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let name = if named.is_some() {
            free_name(&settings, &name)
        } else {
            name
        };
        let created = workspace.create_agent_pairing(vault, &name, choice.scope.clone(), false)?;
        if choice.unattended
            && let Err(error) = give_standing_approvals(workspace, vault, created.pairing.id())
        {
            let _ = workspace.revoke_agent_pairing(vault, created.pairing.id());
            return Err(ApiError::from(error));
        }
        Ok::<_, ApiError>(created)
    });
    let created = match created {
        Ok(created) => created,
        Err(error) => {
            core.autosave();
            return Err(error);
        }
    };
    let pairing = AgentPairingView::of(&created.pairing);
    let Some(tool) = tool else {
        core.autosave();
        let snippet = connect::snippet(named, target, &created.token).map_err(connect_error)?;
        let mut notes = Vec::new();
        if let (Some(named), Some(reason)) = (named, unwritable) {
            notes.push(format!(
                "keefast didn't write {}'s config: {reason}. Meanwhile, add this to it by hand: \
                 it runs the keefast-agent on the tool's PATH.",
                named.name()
            ));
        }
        notes.push(format!(
            "Give the tool's shell {}={} too, so keefast-agent run and store reach keefast.",
            connect::TOKEN_VARIABLE,
            created.token.as_str()
        ));
        return Ok(ConnectedAiTool {
            pairing,
            config_path: None,
            link_target: None,
            backups: Vec::new(),
            snippet: Some(snippet),
            shell_file: None,
            notes,
        });
    };
    let connected = match connect::connect(home, tool, target, &created.token) {
        Ok(connected) => connected,
        Err(error) => {
            core.update(|workspace| workspace.revoke_agent_pairing(vault, created.pairing.id()))?;
            core.autosave();
            return Err(connect_error(error));
        }
    };
    let mut notes = Vec::new();
    notes.extend(revoke_replaced(
        core,
        &connected.replaced,
        created.pairing.id().as_str(),
    ));
    let shell_file = shell_outcome(&connected.shell, &mut notes);
    notes.extend(connected.notes.iter().cloned());
    core.autosave();
    Ok(written(pairing, &connected, shell_file, notes))
}

/// Connects `tool` again to the Vault whose Agent pairing `pairing` its config holds the token
/// of: rewrites the config with that token, then sets the pairing to `choice`.
#[allow(clippy::too_many_arguments)]
fn reconnect(
    core: &Arc<AppCore>,
    home: &Home,
    target: &Target,
    vault: keefast_workspace::VaultId,
    tool: Tool,
    choice: &Choice,
    pairing: &str,
    token: &str,
) -> ApiResult<ConnectedAiTool> {
    let connected = connect::connect(home, tool, target, token).map_err(connect_error)?;
    let paired = core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let paired = settings
            .pairings()
            .iter()
            .find(|candidate| candidate.id().as_str() == pairing)
            .cloned()
            .ok_or_else(|| ApiError::invalid("This Agent pairing was revoked."))?;
        workspace.set_agent_pairing_access(
            vault,
            paired.id(),
            choice.scope.clone(),
            paired.can_create(),
        )?;
        let given: Vec<keefast_core::GroupId> = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?
            .standing_approvals(paired.id())
            .map(keefast_agent::StandingApprovalItem::group)
            .collect();
        for group in given {
            workspace.remove_standing_approval(vault, paired.id(), group)?;
        }
        if choice.unattended {
            give_standing_approvals(workspace, vault, paired.id())?;
        }
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let paired = settings
            .pairing(paired.id())
            .cloned()
            .ok_or_else(|| ApiError::invalid("This Agent pairing was revoked."))?;
        Ok::<_, ApiError>(paired)
    });
    core.autosave();
    let paired = paired?;
    let mut notes = vec![format!(
        "It was connected to this Vault already: its pairing “{}” now has what you chose.",
        paired.name()
    )];
    let shell_file = shell_outcome(&connected.shell, &mut notes);
    notes.extend(connected.notes.iter().cloned());
    Ok(written(
        AgentPairingView::of(&paired),
        &connected,
        shell_file,
        notes,
    ))
}

/// What the app says of a tool whose config it wrote.
fn written(
    pairing: AgentPairingView,
    connected: &connect::Connected,
    shell_file: Option<String>,
    notes: Vec<String>,
) -> ConnectedAiTool {
    ConnectedAiTool {
        pairing,
        config_path: Some(connected.config.display().to_string()),
        link_target: (connected.written != connected.config)
            .then(|| connected.written.display().to_string()),
        backups: connected
            .backups
            .iter()
            .map(|backup| backup.display().to_string())
            .collect(),
        snippet: None,
        shell_file,
        notes,
    }
}

/// Gives `pairing` a Standing approval, with no end date and the shells box unticked, on the
/// Groups Unattended covers, [`keefast_agent::unattended_scope`]: its own subgroup and the Groups
/// of its Pairing scope, none Hidden from Agents and none inside another that gets one, since
/// only the nearest approval counts. The pairing's scope must be set first.
fn give_standing_approvals(
    workspace: &mut Workspace,
    vault: keefast_workspace::VaultId,
    pairing: &keefast_agent::AgentPairingId,
) -> Result<(), keefast_agent::AgentSettingsError> {
    let groups = {
        let settings = workspace
            .agent_settings(vault)
            .ok_or(keefast_workspace::EditVaultError::VaultNotOpen)?;
        let paired = settings
            .pairing(pairing)
            .ok_or(keefast_agent::AgentSettingsError::PairingNotFound)?;
        let open = workspace
            .readable_vault(vault)
            .ok_or(keefast_workspace::EditVaultError::VaultNotOpen)?;
        keefast_agent::unattended_scope(open.vault(), &settings, paired)
    };
    for group in groups {
        workspace.set_standing_approval(
            vault,
            pairing,
            StandingApproval {
                group,
                ends_at: None,
                shells: false,
            },
        )?;
    }
    Ok(())
}

/// The file the shell got the token from, or a note on why it didn't.
pub(super) fn shell_outcome(shell: &Shell, notes: &mut Vec<String>) -> Option<String> {
    match shell {
        Shell::Given { file } => Some(file.display().to_string()),
        Shell::NotGiven { reason } => {
            notes.push(format!(
                "Its shell doesn't get {}: {reason} For keefast-agent run and store, set it \
                 yourself to the token in its config.",
                connect::TOKEN_VARIABLE
            ));
            None
        }
    }
}

/// Revokes the Agent pairing, in any unlocked Vault, whose token the `keefast` server Connect
/// replaced held, unless it is the new one. A Gateway pairing's is left: the user connected a
/// tool, not a Gateway. Says what it did.
pub(super) fn revoke_replaced(core: &AppCore, replaced: &Replaced, new: &str) -> Option<String> {
    let old = match replaced {
        Replaced::Nothing => return None,
        Replaced::WithoutToken => {
            return Some(
                "Its config had a keefast server with no token, as one written by hand: it is \
                 replaced."
                    .to_owned(),
            );
        }
        Replaced::Token(old) => old,
    };
    core.update(|workspace| {
        let Some(held) = held_by(workspace, old) else {
            return Some(
                "It replaced a keefast server whose token no unlocked Vault has: if a locked \
                 Vault has its pairing, revoke it there."
                    .to_owned(),
            );
        };
        if held.pairing == new {
            return None;
        }
        let HeldBy {
            vault,
            vault_name,
            pairing_name,
            gateway,
            ..
        } = held;
        if gateway {
            return Some(format!(
                "Its config held the token of the Gateway pairing “{pairing_name}” of \
                 {vault_name}: the config no longer has it, and the Gateway is still paired."
            ));
        }
        let revoked = vault.resolve_open(workspace).ok().is_some_and(|vault| {
            let id = workspace
                .agent_settings(vault)
                .and_then(|settings| settings.pairing_with_token(old).map(|p| p.id().clone()));
            id.is_some_and(|id| workspace.revoke_agent_pairing(vault, &id).is_ok())
        });
        Some(if revoked {
            format!(
                "It replaced the Agent pairing “{pairing_name}” of {vault_name}, which is revoked."
            )
        } else {
            format!(
                "It replaced the Agent pairing “{pairing_name}” of {vault_name}, which couldn't \
                 be revoked: revoke it in its Vault's settings."
            )
        })
    })
}

/// Disconnects `tool` from `vault`: revokes the Agent pairing `pairing`, then takes keefast out
/// of the tool's config where it still holds that pairing's token.
pub fn disconnect(
    core: &Arc<AppCore>,
    home: &Home,
    vault: VaultId,
    tool: AiTool,
    pairing: &str,
) -> ApiResult<DisconnectedAiTool> {
    let tool = tool
        .tool()
        .ok_or_else(|| ApiError::invalid("Revoke another tool's pairing from its row."))?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    let credential: AgentCredential = core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = settings
            .pairings()
            .iter()
            .find(|candidate| {
                candidate.id().as_str() == pairing && candidate.kind() == PairingKind::Agent
            })
            .ok_or_else(|| ApiError::invalid("This Agent pairing was revoked."))?;
        let credential = pairing.credential();
        workspace.revoke_agent_pairing(vault, pairing.id())?;
        Ok::<_, ApiError>(credential)
    })?;
    core.autosave();
    let removed = connect::disconnect(home, tool, &|token| credential.accepts_token(token));
    let mut left = Vec::new();
    left.extend(left_by(tool, &removed.config, "its keefast server"));
    if let Some(shell) = &removed.shell {
        left.extend(left_by(tool, shell, "its shell's token"));
    }
    Ok(DisconnectedAiTool { left })
}

/// What a removal left in a file, if anything worth saying.
fn left_by(tool: Tool, removal: &Removal, what: &str) -> Option<String> {
    let name = tool.name();
    match removal {
        Removal::Removed { .. } | Removal::NotThere { .. } => None,
        Removal::Elsewhere { file } => Some(format!(
            "{} holds {what} for another pairing, or one changed by hand, so keefast left it.",
            shown(file)
        )),
        Removal::Failed(error) => Some(format!(
            "keefast couldn't take {what} out of {name}'s config: {error}. Its token no longer \
             works."
        )),
    }
}

fn shown(path: &Path) -> String {
    path.display().to_string()
}

#[tauri::command]
#[specta::specta]
pub async fn get_ai_tools(core: Core<'_>, vault: VaultId) -> ApiResult<Vec<AiToolView>> {
    let home = home()?;
    let core = Arc::clone(&core);
    super::blocking(move || tools(&core, &home, vault)).await?
}

/// Connects an AI tool to the Vault through the In-app host: pairs it, with the Groups `scope`
/// besides its own subgroup (none for its own subgroup alone, the root Group for the Whole
/// Vault) and, if `unattended`, a Standing approval on each, then writes the tool's MCP config.
/// Another tool (`other`) is paired as `name` and gets the config to add by hand.
#[tauri::command]
#[specta::specta]
pub async fn connect_ai_tool(
    core: Core<'_>,
    vault: VaultId,
    tool: AiTool,
    name: Option<String>,
    scope: Vec<GroupId>,
    unattended: bool,
) -> ApiResult<ConnectedAiTool> {
    let scope = scope
        .iter()
        .map(GroupId::resolve)
        .collect::<ApiResult<Vec<_>>>()?;
    let home = home()?;
    let (target, unwritable) = in_app_host()?;
    let core = Arc::clone(&core);
    super::blocking(move || {
        connect(
            &core,
            &home,
            &target,
            unwritable.as_deref(),
            vault,
            Choice {
                tool,
                name,
                scope,
                unattended,
            },
        )
    })
    .await?
}

/// Disconnects an AI tool: revokes the Agent pairing `pairing`, which its config holds the token
/// of, and takes keefast out of its config. Ask the user first.
#[tauri::command]
#[specta::specta]
pub async fn disconnect_ai_tool(
    core: Core<'_>,
    vault: VaultId,
    tool: AiTool,
    pairing: String,
) -> ApiResult<DisconnectedAiTool> {
    let home = home()?;
    let core = Arc::clone(&core);
    super::blocking(move || disconnect(&core, &home, vault, tool, &pairing)).await?
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use keefast_agent::{AgentError, AgentRequest, UseSecrets};
    use keefast_core::EntryFields;
    use keefast_workspace::{LocalStorage, UnlockSecrets, VaultLocation};
    use secrecy::SecretString;

    use super::*;
    use crate::core::Launch;
    use crate::core::tests::Recorder;
    use crate::in_app_agents;

    /// The desktop app with a Vault unlocked whose Agent group is `Agents`, with the Entry
    /// `Dev/GitHub`; and a temporary home directory with tools' configs in it.
    struct App {
        core: Arc<AppCore>,
        vault: VaultId,
        home: Home,
        target: Target,
        dir: tempfile::TempDir,
    }

    fn open_copy(core: &AppCore, path: &Path, agent_group: bool) -> keefast_workspace::VaultId {
        fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/keepassxc-kdbx4.kdbx"
            ),
            path,
        )
        .unwrap();
        core.update(|workspace| {
            let vault = workspace
                .open_vault(
                    &VaultLocation::Local(path.to_owned()),
                    &UnlockSecrets::password("fixture-password"),
                )
                .unwrap();
            let root = workspace.vault(vault).unwrap().vault().root().id();
            if agent_group {
                let agents = workspace.create_group(vault, root, "Agents").unwrap();
                workspace.set_agent_group(vault, agents).unwrap();
            }
            let dev = workspace.create_group(vault, root, "Dev").unwrap();
            let fields = EntryFields {
                title: "GitHub".to_owned(),
                password: SecretString::from("ghp_s3cr3t-value-0123456789"),
                ..EntryFields::default()
            };
            workspace.create_entry(vault, dev, &fields).unwrap();
            vault
        })
    }

    fn app_with(agent_group: bool) -> App {
        let dir = tempfile::tempdir().unwrap();
        let core = AppCore::new(
            Workspace::new(Arc::new(LocalStorage)),
            Box::new(Arc::new(Recorder::default())),
            Launch::default(),
        );
        let vault = open_copy(&core, &dir.path().join("vault.kdbx"), agent_group);
        in_app_agents::connect_prompts(&core);
        let home_dir = dir.path().join("home");
        fs::create_dir_all(&home_dir).unwrap();
        // The keefast-agent a config names is there: Connect never names one that isn't.
        fs::write(dir.path().join("keefast-agent"), "keefast-agent").unwrap();
        App {
            core,
            vault: vault.into(),
            home: Home::at(&home_dir),
            target: Target::InAppHost {
                command: dir.path().join("keefast-agent"),
                endpoint: None,
            },
            dir,
        }
    }

    fn app() -> App {
        app_with(true)
    }

    impl App {
        fn vault_id(&self) -> keefast_workspace::VaultId {
            self.core
                .read(|workspace| self.vault.resolve_open(workspace))
                .unwrap()
        }

        fn group(&self, path: &str) -> keefast_core::GroupId {
            let vault = self.vault_id();
            self.core.read(|workspace| {
                let open = workspace.vault(vault).unwrap();
                if path.is_empty() {
                    return open.vault().root().id();
                }
                keefast_agent::group_at_path(open.vault(), path).unwrap()
            })
        }

        fn connect(
            &self,
            tool: AiTool,
            scope: Vec<keefast_core::GroupId>,
            unattended: bool,
        ) -> ApiResult<ConnectedAiTool> {
            connect(
                &self.core,
                &self.home,
                &self.target,
                None,
                self.vault,
                Choice {
                    tool,
                    name: None,
                    scope,
                    unattended,
                },
            )
        }

        fn settings(&self) -> AgentSettings {
            let vault = self.vault_id();
            self.core
                .read(|workspace| workspace.agent_settings(vault))
                .unwrap()
        }

        /// The Groups the pairing called `name` has a Standing approval on, by path.
        fn approvals(&self, name: &str) -> Vec<String> {
            let settings = self.settings();
            let pairing = settings
                .pairings()
                .iter()
                .find(|p| p.name() == name)
                .unwrap();
            let vault = self.vault_id();
            let mut paths: Vec<String> = self.core.read(|workspace| {
                let vault = workspace.vault(vault).unwrap().vault();
                settings
                    .standing_approvals(pairing.id())
                    .map(|item| {
                        let approval = item.approval().unwrap();
                        assert_eq!((approval.ends_at, approval.shells), (None, false));
                        keefast_agent::group_path(vault, item.group()).unwrap()
                    })
                    .collect()
            });
            paths.sort();
            paths
        }

        /// The token in Claude Code's config, as Claude Code would start `keefast-agent mcp`.
        fn claude_code_token(&self) -> String {
            let text = fs::read_to_string(Tool::ClaudeCode.config_path(&self.home)).unwrap();
            let config: serde_json::Value = serde_json::from_str(&text).unwrap();
            let server = &config["mcpServers"]["keefast"];
            let Target::InAppHost { command, .. } = &self.target else {
                unreachable!()
            };
            assert_eq!(server["command"], command.display().to_string());
            assert_eq!(server["args"], serde_json::json!(["mcp"]));
            server["env"]["KEEFAST_AGENT_TOKEN"]
                .as_str()
                .unwrap()
                .to_owned()
        }

        fn names(&self) -> Vec<String> {
            self.settings()
                .pairings()
                .iter()
                .map(|pairing| pairing.name().to_owned())
                .collect()
        }
    }

    fn listed(app: &App, token: &str) -> Vec<String> {
        in_app_agents::handle(&app.core, token, AgentRequest::ListSecrets)
            .unwrap()
            .into_secrets()
            .into_iter()
            .map(|secret| secret.reference.path)
            .collect()
    }

    /// How long a test waits for an answer that should come at once.
    const PATIENCE: Duration = Duration::from_secs(10);

    /// Waits for `running` to finish, failing the test after [`PATIENCE`].
    fn finished<T>(running: std::thread::JoinHandle<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        while !running.is_finished() {
            assert!(
                Instant::now() < deadline,
                "still waiting after {PATIENCE:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        running.join().unwrap()
    }

    /// The Agent's use of `Dev/GitHub` with `gh`, on a thread of its own.
    fn using(app: &App, token: &str) -> std::thread::JoinHandle<Result<String, AgentError>> {
        using_with(app, token, "Dev/GitHub#password", "gh")
    }

    /// The Agent's use of `reference` with `program`, on a thread of its own.
    fn using_with(
        app: &App,
        token: &str,
        reference: &str,
        program: &str,
    ) -> std::thread::JoinHandle<Result<String, AgentError>> {
        let core = Arc::clone(&app.core);
        let token = token.to_owned();
        let reference = reference.to_owned();
        let program = program.to_owned();
        std::thread::spawn(move || {
            in_app_agents::handle(
                &core,
                &token,
                AgentRequest::UseSecrets(UseSecrets {
                    references: vec![reference],
                    command: vec![program, "--version".to_owned()],
                }),
            )
            .map(|reply| reply.into_values()[0].value().to_owned())
        })
    }

    /// Waits for the prompt `using` raises, failing the test if the use is answered without
    /// one or none comes within [`PATIENCE`]; then answers it with `allow`.
    fn prompted<T>(app: &App, using: std::thread::JoinHandle<T>, allow: bool) -> T {
        let deadline = Instant::now() + PATIENCE;
        let prompt = loop {
            if let Some(prompt) = app.core.agent_hosts().front().cloned() {
                break prompt;
            }
            assert!(!using.is_finished(), "the use was answered without asking");
            assert!(Instant::now() < deadline, "no prompt after {PATIENCE:?}");
            std::thread::sleep(Duration::from_millis(10));
        };
        crate::agent_hosts::answer(
            &app.core,
            in_app_agents::LOCAL_HOST,
            &prompt.id,
            allow,
            false,
        )
        .unwrap();
        finished(using)
    }

    /// The Agent's use of `Dev/GitHub`, which must be answered without a prompt.
    fn used(app: &App, token: &str) -> Result<String, AgentError> {
        finished(using(app, token))
    }

    #[test]
    fn connecting_claude_code_to_the_whole_vault_unattended_lets_its_agent_list_and_use_at_once() {
        let app = app();
        let root = app.group("");

        let connected = app.connect(AiTool::ClaudeCode, vec![root], true).unwrap();

        assert_eq!(connected.pairing.name, "Claude Code");
        assert_eq!(
            connected.pairing.scope,
            vec![crate::dto::GroupId::from(root)]
        );
        assert_eq!(app.approvals("Claude Code"), [String::new()]);
        let token = app.claude_code_token();
        assert!(
            listed(&app, &token).contains(&"Dev/GitHub".to_owned()),
            "the Whole Vault"
        );
        assert_eq!(used(&app, &token).unwrap(), "ghp_s3cr3t-value-0123456789");
        let settings = app
            .dir
            .path()
            .join("home")
            .join(".claude")
            .join("settings.json");
        assert_eq!(connected.shell_file, Some(settings.display().to_string()));
        let shell: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(settings).unwrap()).unwrap();
        assert_eq!(shell["env"]["KEEFAST_AGENT_TOKEN"], token);
    }

    #[test]
    fn by_default_a_tool_reaches_only_its_own_subgroup_and_without_unattended_its_uses_ask() {
        let app = app();

        let connected = app.connect(AiTool::ClaudeCode, Vec::new(), false).unwrap();

        assert!(connected.pairing.scope.is_empty());
        assert!(app.approvals("Claude Code").is_empty());
        let token = app.claude_code_token();
        assert!(listed(&app, &token).is_empty(), "Dev isn't in its scope");
        assert!(matches!(
            used(&app, &token),
            Err(AgentError::UnknownReference(_))
        ));
    }

    #[test]
    fn unattended_by_default_puts_the_standing_approval_on_its_own_subgroup() {
        let app = app();

        app.connect(AiTool::ClaudeCode, Vec::new(), true).unwrap();

        assert_eq!(app.approvals("Claude Code"), ["Agents/Claude Code"]);
    }

    #[test]
    fn unattended_with_chosen_groups_puts_a_standing_approval_on_each_and_on_its_own_subgroup() {
        let app = app();
        let dev = app.group("Dev");
        let vault = app.vault_id();
        let general = app.core.update(|workspace| {
            let root = workspace.vault(vault).unwrap().vault().root().id();
            workspace.create_group(vault, root, "Ops").unwrap()
        });

        app.connect(AiTool::Codex, vec![dev, general], true)
            .unwrap();

        assert_eq!(app.approvals("Codex"), ["Agents/Codex", "Dev", "Ops"]);
    }

    #[test]
    fn without_unattended_a_use_in_its_scope_is_put_to_the_user() {
        let app = app();
        let dev = app.group("Dev");

        app.connect(AiTool::ClaudeCode, vec![dev], false).unwrap();

        let token = app.claude_code_token();
        assert_eq!(listed(&app, &token), ["Dev/GitHub"]);
        let using = using(&app, &token);
        assert!(prompted(&app, using, false).is_err(), "the user said no");
    }

    #[test]
    fn without_unattended_under_a_default_agent_policy_of_always_deny_a_use_is_refused_unasked() {
        let app = app();
        let dev = app.group("Dev");
        let vault = app.vault_id();
        app.core
            .update(|workspace| {
                workspace.set_default_agent_policy(vault, keefast_agent::DefaultAgentPolicy::Deny)
            })
            .unwrap();

        app.connect(AiTool::ClaudeCode, vec![dev], false).unwrap();

        let token = app.claude_code_token();
        assert!(matches!(used(&app, &token), Err(AgentError::Denied { .. })));
        assert!(app.core.agent_hosts().front().is_none(), "nobody was asked");
    }

    #[test]
    fn unattended_on_the_whole_vault_reaches_nothing_hidden_and_cargo_still_asks() {
        let app = app();
        let vault = app.vault_id();
        let (dev, personal) = (
            app.group("Dev"),
            app.core.update(|workspace| {
                let root = workspace.vault(vault).unwrap().vault().root().id();
                let personal = workspace.create_group(vault, root, "Banking").unwrap();
                let fields = EntryFields {
                    title: "bank".to_owned(),
                    password: SecretString::from("bank-s3cr3t-value"),
                    ..EntryFields::default()
                };
                workspace.create_entry(vault, personal, &fields).unwrap();
                workspace
                    .set_group_hidden_from_agents(vault, personal, true)
                    .unwrap();
                personal
            }),
        );
        let root = app.group("");

        // The Whole Vault as the scope picker sends it once Groups were ticked before it.
        app.connect(AiTool::ClaudeCode, vec![dev, root, personal], true)
            .unwrap();

        assert_eq!(app.approvals("Claude Code"), [String::new()]);
        let token = app.claude_code_token();
        let listing = listed(&app, &token);
        assert!(listing.contains(&"Dev/GitHub".to_owned()), "{listing:?}");
        assert!(
            !listing.iter().any(|path| path.starts_with("Banking")),
            "{listing:?}"
        );
        let hidden = finished(using_with(&app, &token, "Banking/bank#password", "gh"));
        assert!(
            matches!(hidden, Err(AgentError::UnknownReference(_))),
            "{hidden:?}"
        );
        assert_eq!(used(&app, &token).unwrap(), "ghp_s3cr3t-value-0123456789");
        let cargo = using_with(&app, &token, "Dev/GitHub#password", "cargo");
        assert_eq!(
            prompted(&app, cargo, true).unwrap(),
            "ghp_s3cr3t-value-0123456789"
        );
    }

    #[test]
    fn unattended_with_chosen_groups_uses_an_entry_of_its_own_subgroup_without_asking() {
        let app = app();
        let dev = app.group("Dev");
        let connected = app.connect(AiTool::ClaudeCode, vec![dev], true).unwrap();
        let vault = app.vault_id();
        let own = connected.pairing.group.resolve().unwrap();
        app.core.update(|workspace| {
            let fields = EntryFields {
                title: "minted".to_owned(),
                password: SecretString::from("minted-s3cr3t-value"),
                ..EntryFields::default()
            };
            workspace.create_entry(vault, own, &fields).unwrap();
        });

        let token = app.claude_code_token();
        let minted = finished(using_with(
            &app,
            &token,
            "Agents/Claude Code/minted#password",
            "gh",
        ));

        assert_eq!(minted.unwrap(), "minted-s3cr3t-value");
        assert_eq!(app.approvals("Claude Code"), ["Agents/Claude Code", "Dev"]);
    }

    #[test]
    fn unattended_gives_no_approval_on_its_own_subgroup_while_the_agent_group_is_hidden() {
        let app = app();
        let dev = app.group("Dev");
        let agents = app.group("Agents");
        let vault = app.vault_id();
        app.core
            .update(|workspace| workspace.set_group_hidden_from_agents(vault, agents, true))
            .unwrap();

        app.connect(AiTool::ClaudeCode, vec![dev], true).unwrap();

        assert_eq!(app.approvals("Claude Code"), ["Dev"]);
    }

    #[test]
    fn an_always_ask_entry_still_asks_a_tool_connected_unattended_on_the_whole_vault() {
        let app = app();
        let root = app.group("");
        let dev = app.group("Dev");
        let vault = app.vault_id();
        let github = app.core.read(|workspace| {
            let open = workspace.vault(vault).unwrap().vault();
            open.group(dev).unwrap().entries()[0].id()
        });
        app.core
            .update(|workspace| workspace.set_always_ask(vault, github, true))
            .unwrap();

        app.connect(AiTool::ClaudeCode, vec![root], true).unwrap();

        assert_eq!(app.approvals("Claude Code"), [String::new()]);
        let token = app.claude_code_token();
        let using = using(&app, &token);
        assert_eq!(
            prompted(&app, using, true).unwrap(),
            "ghp_s3cr3t-value-0123456789"
        );
    }

    #[test]
    fn unattended_on_groups_one_inside_another_approves_the_outer_one_and_its_own_subgroup() {
        let app = app();
        let dev = app.group("Dev");
        let vault = app.vault_id();
        let ci = app
            .core
            .update(|workspace| workspace.create_group(vault, dev, "CI"))
            .unwrap();

        app.connect(AiTool::Codex, vec![ci, dev], true).unwrap();

        assert_eq!(app.approvals("Codex"), ["Agents/Codex", "Dev"]);
    }

    #[test]
    fn the_tools_list_shows_which_are_connected_to_this_vault_and_through_which_pairing() {
        let app = app();
        let connected = app.connect(AiTool::Cursor, Vec::new(), false).unwrap();
        let elsewhere = Tool::GeminiCli.config_path(&app.home);
        fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
        fs::write(
            &elsewhere,
            r#"{"mcpServers":{"keefast":{"command":"keefast-agent","args":["mcp"],"env":{"KEEFAST_AGENT_TOKEN":"kfa_another-vaults"}}}}"#,
        )
        .unwrap();
        let unreadable = Tool::ClaudeDesktop.config_path(&app.home);
        fs::create_dir_all(unreadable.parent().unwrap()).unwrap();
        fs::write(&unreadable, "{ broken").unwrap();

        let shown = tools(&app.core, &app.home, app.vault).unwrap();

        let of = |tool: AiTool| shown.iter().find(|view| view.tool == tool).unwrap();
        assert_eq!(
            of(AiTool::Cursor).connection,
            AiToolConnection::Here {
                pairing: connected.pairing.id.clone(),
                pairing_name: "Cursor".to_owned(),
            }
        );
        assert_eq!(
            of(AiTool::GeminiCli).connection,
            AiToolConnection::Elsewhere {
                held_by: None,
                has_token: true
            }
        );
        assert!(matches!(
            of(AiTool::ClaudeDesktop).connection,
            AiToolConnection::Unreadable { .. }
        ));
        assert_eq!(of(AiTool::Codex).connection, AiToolConnection::None);
        assert!(of(AiTool::Cursor).shell_not_given.is_some());
        assert!(of(AiTool::ClaudeCode).shell_not_given.is_none());
        assert_eq!(shown.len(), 6);
    }

    #[test]
    fn disconnecting_revokes_the_pairing_and_takes_keefast_out_of_the_tools_files() {
        let app = app();
        let path = Tool::ClaudeCode.config_path(&app.home);
        fs::write(&path, "{\n  \"theme\": \"dark\"\n}\n").unwrap();
        let connected = app.connect(AiTool::ClaudeCode, Vec::new(), true).unwrap();
        let token = app.claude_code_token();

        let disconnected = disconnect(
            &app.core,
            &app.home,
            app.vault,
            AiTool::ClaudeCode,
            &connected.pairing.id,
        )
        .unwrap();

        assert!(disconnected.left.is_empty(), "{:?}", disconnected.left);
        assert!(app.names().is_empty());
        assert_eq!(
            in_app_agents::handle(&app.core, &token, AgentRequest::ListSecrets),
            Err(AgentError::NotPaired)
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n  \"theme\": \"dark\"\n}\n"
        );
        let shell = fs::read_to_string(app.dir.path().join("home/.claude/settings.json")).unwrap();
        assert!(!shell.contains("KEEFAST_AGENT_TOKEN"), "{shell}");
    }

    #[test]
    fn disconnecting_a_config_that_now_points_elsewhere_still_revokes_and_says_what_was_left() {
        let app = app();
        let connected = app.connect(AiTool::Cursor, Vec::new(), false).unwrap();
        let path = Tool::Cursor.config_path(&app.home);
        let edited = fs::read_to_string(&path)
            .unwrap()
            .replace("kfa_", "kfa_edited-by-hand-");
        fs::write(&path, &edited).unwrap();

        let disconnected = disconnect(
            &app.core,
            &app.home,
            app.vault,
            AiTool::Cursor,
            &connected.pairing.id,
        )
        .unwrap();

        assert!(
            app.names().is_empty(),
            "the pairing is revoked all the same"
        );
        assert_eq!(disconnected.left.len(), 1, "{:?}", disconnected.left);
        assert!(
            disconnected.left[0].contains("left it"),
            "{:?}",
            disconnected.left
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    }

    #[test]
    fn disconnecting_a_config_gone_or_unreadable_still_revokes_and_says_what_was_left() {
        let app = app();
        let connected = app.connect(AiTool::GeminiCli, Vec::new(), false).unwrap();
        let path = Tool::GeminiCli.config_path(&app.home);
        fs::write(&path, "{ not json").unwrap();

        let disconnected = disconnect(
            &app.core,
            &app.home,
            app.vault,
            AiTool::GeminiCli,
            &connected.pairing.id,
        )
        .unwrap();

        assert!(app.names().is_empty());
        assert_eq!(disconnected.left.len(), 1, "{:?}", disconnected.left);
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");

        let again = app.connect(AiTool::Cursor, Vec::new(), false).unwrap();
        fs::remove_file(Tool::Cursor.config_path(&app.home)).unwrap();
        let gone = disconnect(
            &app.core,
            &app.home,
            app.vault,
            AiTool::Cursor,
            &again.pairing.id,
        )
        .unwrap();
        assert!(app.names().is_empty());
        assert!(gone.left.is_empty(), "nothing was left: {:?}", gone.left);
    }

    #[test]
    fn a_pairing_that_cant_be_made_leaves_the_tools_config_untouched() {
        let app = app_with(false);
        let path = Tool::Cursor.config_path(&app.home);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{\"mcpServers\": {}}\n").unwrap();

        let refused = app.connect(AiTool::Cursor, Vec::new(), false);

        assert!(refused.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"mcpServers\": {}}\n");
        assert!(!app.home.backups(Tool::Cursor).exists());
    }

    #[test]
    fn a_config_that_cant_be_written_leaves_no_pairing_behind() {
        let app = app();
        let path = Tool::Codex.config_path(&app.home);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[mcp_servers\n").unwrap();

        let refused = app.connect(AiTool::Codex, Vec::new(), true);

        assert!(
            matches!(
                refused,
                Err(ApiError {
                    kind: ErrorKind::Invalid,
                    ..
                })
            ),
            "{refused:?}"
        );
        assert!(app.names().is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "[mcp_servers\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_write_that_fails_after_pairing_revokes_the_new_pairing() {
        use std::os::unix::fs::PermissionsExt;

        let app = app();
        let path = Tool::Cursor.config_path(&app.home);
        let dir = path.parent().unwrap().to_owned();
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "{}\n").unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
        // Permissions don't hold root back.
        if fs::write(dir.join("probe"), "").is_ok() {
            return;
        }

        let refused = app.connect(AiTool::Cursor, Vec::new(), true);

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            matches!(
                refused,
                Err(ApiError {
                    kind: ErrorKind::Io,
                    ..
                })
            ),
            "{refused:?}"
        );
        assert!(app.names().is_empty(), "the pairing made for it is revoked");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}\n");
    }

    #[test]
    fn connecting_again_to_the_same_vault_keeps_its_pairing_and_token_and_sets_what_was_chosen() {
        let app = app();
        let first = app.connect(AiTool::ClaudeCode, Vec::new(), true).unwrap();
        let token = app.claude_code_token();
        let dev = app.group("Dev");

        let again = app.connect(AiTool::ClaudeCode, vec![dev], false).unwrap();

        assert_eq!(again.pairing.id, first.pairing.id);
        assert_eq!(app.names(), ["Claude Code"]);
        assert_eq!(app.claude_code_token(), token);
        assert_eq!(again.pairing.scope, vec![crate::dto::GroupId::from(dev)]);
        assert!(
            app.approvals("Claude Code").is_empty(),
            "Unattended is off now"
        );
        assert_eq!(listed(&app, &token), ["Dev/GitHub"]);
    }

    #[test]
    fn connecting_it_to_another_vault_replaces_its_pairing_and_revokes_the_old_one() {
        let app = app();
        let first = app.connect(AiTool::ClaudeCode, Vec::new(), true).unwrap();
        assert_eq!(app.approvals("Claude Code"), ["Agents/Claude Code"]);
        let old_token = app.claude_code_token();
        let other = open_copy(&app.core, &app.dir.path().join("other.kdbx"), true);

        let replaced = connect(
            &app.core,
            &app.home,
            &app.target,
            None,
            other.into(),
            Choice {
                tool: AiTool::ClaudeCode,
                name: None,
                scope: Vec::new(),
                unattended: false,
            },
        )
        .unwrap();

        assert_ne!(replaced.pairing.id, first.pairing.id);
        assert!(
            app.names().is_empty(),
            "the first Vault's pairing is revoked"
        );
        assert!(
            replaced.notes.iter().any(|note| note.contains("revoked")),
            "{:?}",
            replaced.notes
        );
        assert_eq!(
            in_app_agents::handle(&app.core, &old_token, AgentRequest::ListSecrets),
            Err(AgentError::NotPaired)
        );
        // Its Standing approval went with it, left empty in the Vault so a Merge keeps the
        // removal.
        let vault = app.vault_id();
        let old_items: Vec<(String, String)> = app.core.read(|workspace| {
            let prefix = format!("keefast_AGENT_STANDING_{}_", first.pairing.id);
            workspace
                .vault(vault)
                .unwrap()
                .vault()
                .custom_data()
                .filter(|(key, _)| key.starts_with(&prefix))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect()
        });
        assert_eq!(old_items.len(), 1, "{old_items:?}");
        assert!(
            old_items.iter().all(|(_, value)| value.is_empty()),
            "{old_items:?}"
        );
        let new_token = app.claude_code_token();
        assert!(in_app_agents::handle(&app.core, &new_token, AgentRequest::ListSecrets).is_ok());
    }

    #[test]
    fn another_tool_gets_a_pairing_by_the_name_given_and_the_snippet_with_its_token() {
        let app = app();

        let connected = connect(
            &app.core,
            &app.home,
            &app.target,
            None,
            app.vault,
            Choice {
                tool: AiTool::Other,
                name: Some("Zed".to_owned()),
                scope: Vec::new(),
                unattended: false,
            },
        )
        .unwrap();

        assert_eq!(connected.pairing.name, "Zed");
        assert!(connected.config_path.is_none());
        let snippet: serde_json::Value =
            serde_json::from_str(connected.snippet.as_deref().unwrap()).unwrap();
        let token = snippet["mcpServers"]["keefast"]["env"]["KEEFAST_AGENT_TOKEN"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(in_app_agents::handle(&app.core, &token, AgentRequest::ListSecrets).is_ok());
        assert!(
            fs::read_dir(app.home.path()).unwrap().next().is_none(),
            "no file is written"
        );
    }

    /// A config for `tool` with a `keefast` server holding `token`, or none, as one written by
    /// hand.
    fn written_by_hand(app: &App, tool: Tool, token: Option<&str>) -> PathBuf {
        let path = tool.config_path(&app.home);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let env = token.map_or(String::new(), |token| {
            format!(r#", "env": {{"KEEFAST_AGENT_TOKEN": "{token}"}}"#)
        });
        fs::write(
            &path,
            format!(r#"{{"mcpServers": {{"keefast": {{"command": "keefast-agent", "args": ["mcp"]{env}}}}}}}"#),
        )
        .unwrap();
        path
    }

    /// A Gateway pairing of the app's Vault, and its token.
    fn gateway(app: &App) -> String {
        let vault = app.vault_id();
        app.core
            .update(|workspace| {
                workspace.create_gateway_pairing(vault, "agentes", Vec::new(), false)
            })
            .unwrap()
            .token
            .to_string()
    }

    #[test]
    fn the_tools_list_says_whose_token_a_config_holds_before_it_is_replaced() {
        let app = app();
        let other = open_copy(&app.core, &app.dir.path().join("other.kdbx"), true);
        connect(
            &app.core,
            &app.home,
            &app.target,
            None,
            other.into(),
            Choice {
                tool: AiTool::Cursor,
                name: None,
                scope: Vec::new(),
                unattended: false,
            },
        )
        .unwrap();
        written_by_hand(&app, Tool::GeminiCli, None);
        let gateway = gateway(&app);
        written_by_hand(&app, Tool::ClaudeDesktop, Some(&gateway));

        let shown = tools(&app.core, &app.home, app.vault).unwrap();

        let of = |tool: AiTool| {
            shown
                .iter()
                .find(|view| view.tool == tool)
                .unwrap()
                .connection
                .clone()
        };
        let AiToolConnection::Elsewhere {
            held_by: Some(cursor),
            has_token: true,
        } = of(AiTool::Cursor)
        else {
            panic!("{:?}", of(AiTool::Cursor))
        };
        assert_eq!(
            (cursor.vault, cursor.pairing_name.as_str(), cursor.gateway),
            (other.into(), "Cursor", false)
        );
        assert_eq!(
            of(AiTool::GeminiCli),
            AiToolConnection::Elsewhere {
                held_by: None,
                has_token: false
            }
        );
        let AiToolConnection::Elsewhere {
            held_by: Some(desktop),
            has_token: true,
        } = of(AiTool::ClaudeDesktop)
        else {
            panic!("{:?}", of(AiTool::ClaudeDesktop))
        };
        assert_eq!(
            (
                desktop.vault,
                desktop.pairing_name.as_str(),
                desktop.gateway
            ),
            (app.vault, "agentes", true)
        );
    }

    #[test]
    fn connecting_over_a_gateways_token_leaves_the_gateway_paired_and_says_so() {
        let app = app();
        let gateway = gateway(&app);
        written_by_hand(&app, Tool::Cursor, Some(&gateway));

        let connected = app.connect(AiTool::Cursor, Vec::new(), false).unwrap();

        assert!(
            app.names().contains(&"agentes".to_owned()),
            "{:?}",
            app.names()
        );
        assert!(
            connected
                .notes
                .iter()
                .any(|note| note.contains("Gateway pairing “agentes”")
                    && note.contains("still paired")),
            "{:?}",
            connected.notes
        );
    }

    #[test]
    fn connecting_over_a_keefast_server_with_no_token_says_it_replaced_it() {
        let app = app();
        written_by_hand(&app, Tool::GeminiCli, None);

        let connected = app.connect(AiTool::GeminiCli, Vec::new(), false).unwrap();

        assert!(
            connected
                .notes
                .iter()
                .any(|note| note.contains("no token") && note.contains("replaced")),
            "{:?}",
            connected.notes
        );
    }

    #[test]
    fn the_result_names_the_backups_keefast_made() {
        let app = app();
        let path = written_by_hand(&app, Tool::ClaudeCode, None);

        let connected = app.connect(AiTool::ClaudeCode, Vec::new(), false).unwrap();

        assert_eq!(connected.backups.len(), 1, "{:?}", connected.backups);
        let backup = PathBuf::from(&connected.backups[0]);
        assert!(backup.starts_with(app.home.backups(Tool::ClaudeCode)));
        assert!(
            fs::read_to_string(backup)
                .unwrap()
                .contains("keefast-agent")
        );
        assert!(connected.link_target.is_none());
        assert!(
            fs::read_to_string(path)
                .unwrap()
                .contains(&app.claude_code_token())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_config_that_is_a_link_is_named_with_where_it_leads() {
        let app = app();
        let dotfiles = app.home.path().join("dotfiles");
        fs::create_dir_all(&dotfiles).unwrap();
        let real = dotfiles.join("mcp.json");
        fs::write(&real, "{}\n").unwrap();
        let path = Tool::Cursor.config_path(&app.home);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();

        let connected = app.connect(AiTool::Cursor, Vec::new(), false).unwrap();

        assert_eq!(connected.config_path, Some(path.display().to_string()));
        assert_eq!(
            connected.link_target,
            Some(fs::canonicalize(&real).unwrap().display().to_string())
        );
    }

    #[test]
    fn with_no_lasting_keefast_agent_a_tool_gets_its_snippet_and_no_config() {
        let app = app();
        let unnamed = Target::InAppHost {
            command: PathBuf::from("keefast-agent"),
            endpoint: None,
        };

        let connected = connect(
            &app.core,
            &app.home,
            &unnamed,
            Some("keefast runs from the Nix store"),
            app.vault,
            Choice {
                tool: AiTool::Codex,
                name: None,
                scope: Vec::new(),
                unattended: false,
            },
        )
        .unwrap();

        assert!(connected.config_path.is_none());
        let snippet = connected.snippet.as_deref().unwrap();
        assert!(snippet.starts_with("[mcp_servers.keefast]"), "{snippet}");
        assert!(
            connected
                .notes
                .iter()
                .any(|note| note.contains("keefast runs from the Nix store")),
            "{:?}",
            connected.notes
        );
        assert!(
            !Tool::Codex.config_path(&app.home).exists(),
            "no config is written"
        );
        assert_eq!(app.names(), ["Codex"]);
    }
}
