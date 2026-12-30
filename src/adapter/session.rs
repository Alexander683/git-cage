//! Translate a task's session policy into host-specific arguments. Never consult
//! agent state on disk or ask the host to list its conversations.
use super::{AgentAdapter, CommandSpec};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunMode<'a> {
    Independent,
    Start,
    Resume(Option<&'a str>),
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) enum Capture {
    Codex,
    CodexJson,
    Dsh,
    Gemini,
    OpenCode,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) enum SessionPlan {
    #[default]
    Independent,
    /// Resume a known ID without changing it, even on failure.
    Continue,
    /// The host must accept a requested identity before it becomes authoritative.
    Confirm(String),
    Observe(Option<Capture>),
}

pub(crate) fn valid_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
        && id != "00000000-0000-0000-0000-000000000000"
}

fn new_uuid() -> Result<String> {
    let mut bytes = [0u8; 16];
    #[cfg(unix)]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(&mut bytes))
            .context("Generating a Claude session UUID")?;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        // SAFETY: the system RNG takes a null provider and fills exactly this buffer.
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        ensure!(
            status >= 0,
            "Generating a Claude session UUID failed ({status})"
        );
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let id = u128::from_be_bytes(bytes);
    Ok(format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        id >> 96,
        (id >> 80) as u16,
        (id >> 64) as u16,
        (id >> 48) as u16,
        id & 0xffff_ffff_ffff
    ))
}

fn option<'a>(args: &'a [String], flags: &[&str]) -> Result<Option<&'a str>> {
    let mut value = None;
    for (i, arg) in args.iter().enumerate() {
        let (name, attached) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        if flags.contains(&name) {
            ensure!(value.is_none(), "Duplicate host option {name}");
            value = Some(
                attached
                    .or_else(|| args.get(i + 1).map(String::as_str))
                    .filter(|v| !v.is_empty() && !v.starts_with('-'))
                    .with_context(|| format!("Expected a value for {name}"))?,
            );
        }
    }
    Ok(value)
}

fn capture(agent: &str, args: &[String]) -> Result<Option<Capture>> {
    let json = args.iter().any(|arg| arg == "--json");
    Ok(match agent {
        "codex" if json => Some(Capture::CodexJson),
        "codex" => Some(Capture::Codex),
        "dsh" if json => Some(Capture::Dsh),
        "gemini" if option(args, &["--output-format", "-o"])? == Some("stream-json") => {
            Some(Capture::Gemini)
        }
        "opencode" if option(args, &["--format"])? == Some("json") => Some(Capture::OpenCode),
        _ => None,
    })
}

pub(crate) fn valid_id(agent: &str, id: &str) -> bool {
    match agent {
        "codex" | "claude" | "gemini" => valid_uuid(id),
        "dsh" | "opencode" => {
            !id.trim().is_empty()
                && id.len() <= 256
                && !id.starts_with('-')
                && !id.chars().any(char::is_control)
        }
        _ => false,
    }
}

fn host_session<'a>(agent: &str, args: &'a [String]) -> Result<Option<&'a str>> {
    let reserved: &[&str] = match agent {
        "codex" => &["--last", "resume", "--ephemeral"],
        "claude" => &[
            "--session-id",
            "--resume",
            "-r",
            "--continue",
            "-c",
            "--fork-session",
            "--no-session-persistence",
        ],
        "gemini" => &["--session-id"],
        "opencode" => &["--continue", "-c", "--fork"],
        "aider" => &["--restore-chat-history"],
        _ => &[],
    };
    // An attached selector must not override an exact resume or a one-shot run.
    let short = match agent {
        "claude" | "gemini" => Some("-r"),
        "opencode" => Some("-s"),
        _ => None,
    };
    for arg in args {
        let name = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        if let Some(flag) = short {
            ensure!(
                name == flag || !name.starts_with(flag),
                "Cage manages the {agent} session. Remove the attached {flag} option."
            );
        }
        ensure!(
            !reserved.contains(&name),
            "Cage manages the {agent} session. Remove the host option {name}."
        );
    }
    let flags: &[&str] = match agent {
        "dsh" => &["--session-id"],
        "gemini" => &["--resume", "-r"],
        "opencode" => &["--session", "-s"],
        _ => return Ok(None),
    };
    let explicit = option(args, flags)?;
    if let Some(id) = explicit {
        ensure!(valid_id(agent, id), "Invalid {agent} session ID");
    }
    Ok(explicit)
}

pub(crate) fn prepare(
    adapter: &dyn AgentAdapter,
    custom: bool,
    mode: RunMode<'_>,
    prompt: Option<&str>,
    auto_approve: bool,
    args: &[String],
) -> Result<(CommandSpec, SessionPlan)> {
    let agent = adapter.id();
    let build = || adapter.build_command(prompt, auto_approve, args);
    if agent == "generic" {
        return Ok((build()?, SessionPlan::Independent));
    }
    // A custom adapter may shadow a built-in name. Its argument grammar is opaque.
    let explicit = if custom {
        None
    } else {
        host_session(agent, args)?
    };
    if mode == RunMode::Independent {
        ensure!(
            explicit.is_none(),
            "--one-shot cannot resume a host session"
        );
        return Ok((build()?, SessionPlan::Independent));
    }
    if let RunMode::Resume(Some(saved)) = mode {
        ensure!(!custom && valid_id(agent, saved),
            "The saved session is incompatible with the current '{agent}' adapter. Restore the original adapter.");
        if let Some(requested) = explicit {
            ensure!(
                requested == saved,
                "The requested session conflicts with the task's primary session"
            );
            return Ok((build()?, SessionPlan::Continue));
        }
        let mut spec = build()?;
        match agent {
            "codex" => spec.args.splice(1..1, ["resume".into(), saved.into()]),
            "claude" | "gemini" => spec.args.splice(..0, ["--resume".into(), saved.into()]),
            "dsh" => spec
                .args
                .splice(1..1, ["--session-id".into(), saved.into()]),
            "opencode" => spec.args.splice(1..1, ["--session".into(), saved.into()]),
            _ => bail!("Adapter '{agent}' does not support exact session recovery"),
        };
        return Ok((spec, SessionPlan::Continue));
    }
    if let Some(id) = explicit {
        return Ok((build()?, SessionPlan::Confirm(id.into())));
    }
    if !custom && agent == "claude" && mode == RunMode::Start {
        let id = new_uuid()?;
        let mut spec = build()?;
        spec.args.splice(..0, ["--session-id".into(), id.clone()]);
        return Ok((spec, SessionPlan::Confirm(id)));
    }
    let spec = if mode == RunMode::Start {
        build()?
    } else {
        adapter.resume_command(prompt, auto_approve, args)?
    };
    let observe = if custom { None } else { capture(agent, args)? };
    Ok((spec, SessionPlan::Observe(observe)))
}
