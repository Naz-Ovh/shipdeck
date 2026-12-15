//! Maps typed agent requests to their operations.

use std::future::Future;

use anyhow::Result;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use shipdeck_protocol::connection::Handle;
use shipdeck_protocol::message::agent::{
    AgentCommandLease, AgentHello, AgentHelloResult, AgentPing, AgentRunCommand, AgentShutdown,
    BACKUP_CREATE, BACKUP_RESTORE, CLEANUP_WORK, COMMAND_LEASE, CREATE_APP_DIR, DISCARD_RELEASE,
    EVENT_APPEND, EVENTS_AFTER, EVENTS_RECENT, HASH_CURRENT, HEALTH_FETCH, HEALTH_PROBE, HELLO,
    HashCurrent, INSPECT_WORK, INSTALL_UNIT, LINK_SHARED, LOCK_PROJECT, LOGS_FOLLOW, LOGS_STOP,
    PING, PREPARE_PROJECT, PROTOCOL, ProjectLock, RELEASE_CONTENTS, RELEASE_DROP, RELEASE_FILES,
    RELEASE_READ_FILE, RELEASES_LIST, RETIRE_PROCESS, RUN_COMMAND, SERVER_FACTS, SERVICE_CONTROL,
    SERVICE_STATUS, SHUTDOWN, STATIC_STATUS, SWITCH_RELEASE, UNLOCK_PROJECT, UNPACK_RELEASE,
    UPLOAD_PREPARE,
};
use shipdeck_protocol::wire::{ErrorObject, Id, code};

/// Answers one request; returns true when the connection should close.
pub(crate) async fn request(
    connection: &Handle,
    state: &mut crate::serve::State,
    id: Id,
    method: &str,
    params: Value,
) -> Result<bool> {
    let locks = &mut state.locks;
    let logs = &state.logs;
    let commands = &state.commands;
    let login_env = &state.login_env;
    if !mutation_allowed(connection, locks, &id, method, &params)? {
        return Ok(false);
    }
    match method {
        HELLO | PING | SHUTDOWN => return session(connection, id, method, params, login_env),
        EVENT_APPEND | EVENTS_AFTER | EVENTS_RECENT | INSPECT_WORK | LINK_SHARED
        | RELEASES_LIST | RELEASE_FILES | RELEASE_CONTENTS | RELEASE_READ_FILE | RELEASE_DROP
        | BACKUP_CREATE | BACKUP_RESTORE | HEALTH_FETCH | HEALTH_PROBE | CLEANUP_WORK
        | DISCARD_RELEASE | SERVER_FACTS | UNPACK_RELEASE | PREPARE_PROJECT | CREATE_APP_DIR
        | INSTALL_UNIT | RETIRE_PROCESS | STATIC_STATUS | SWITCH_RELEASE | HASH_CURRENT => {
            operations(connection, id, method, params, login_env).await?;
        }
        SERVICE_STATUS | SERVICE_CONTROL => {
            service(connection, id, method, params, login_env).await?;
        }
        LOGS_FOLLOW | LOGS_STOP => {
            log_requests(connection, id, method, params, login_env, logs).await?;
        }
        RUN_COMMAND | COMMAND_LEASE => {
            command_requests(connection, id, method, params, login_env, commands).await?;
        }
        LOCK_PROJECT => lock_operation(connection, locks, id, params, true)?,
        UNLOCK_PROJECT => lock_operation(connection, locks, id, params, false)?,
        UPLOAD_PREPARE => upload(connection, id, params, locks).await?,
        _ => connection.answer_error(
            id,
            ErrorObject::new(
                code::METHOD_NOT_FOUND,
                format!("this agent has no method {method:?}"),
            ),
        )?,
    }
    Ok(false)
}

/// Handshake, ping and shutdown requests.
fn session(
    connection: &Handle,
    id: Id,
    method: &str,
    params: Value,
    login_env: &crate::login_env::LoginEnv,
) -> Result<bool> {
    match method {
        HELLO => hello(connection, id, params, login_env),
        PING => {
            connection.answer(id, &AgentPing {})?;
            Ok(false)
        }
        SHUTDOWN => {
            connection.answer(id, &AgentShutdown {})?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// State, files, releases, backup, health, cleanup, hosting and project requests.
async fn operations(
    connection: &Handle,
    id: Id,
    method: &str,
    params: Value,
    login_env: &crate::login_env::LoginEnv,
) -> Result<()> {
    match method {
        EVENT_APPEND => operation(connection, id, params, crate::state::append).await?,
        EVENTS_AFTER => operation(connection, id, params, crate::state::after).await?,
        EVENTS_RECENT => operation(connection, id, params, crate::state::recent).await?,
        INSPECT_WORK => operation(connection, id, params, crate::files::inspect_work).await?,
        LINK_SHARED => operation(connection, id, params, crate::files::link_shared).await?,
        RELEASES_LIST => {
            operation(
                connection,
                id,
                params,
                |asked: shipdeck_protocol::message::agent::AgentReleasesRequest| async move {
                    crate::releases::list(asked.root).await
                },
            )
            .await?;
        }
        RELEASE_FILES => operation(connection, id, params, crate::releases::files).await?,
        RELEASE_CONTENTS => {
            operation(connection, id, params, crate::inspect_release::contents).await?;
        }
        RELEASE_READ_FILE => {
            operation(connection, id, params, crate::inspect_release::read).await?;
        }
        RELEASE_DROP => {
            operation(connection, id, params, crate::inspect_release::drop_one).await?;
        }
        BACKUP_CREATE => operation(connection, id, params, crate::backup::create).await?,
        BACKUP_RESTORE => operation(connection, id, params, crate::backup::restore).await?,
        HEALTH_FETCH => {
            environment_operation(connection, id, params, login_env, crate::health::fetch).await?;
        }
        HEALTH_PROBE => {
            environment_operation(connection, id, params, login_env, crate::health::probe).await?;
        }
        CLEANUP_WORK => operation(connection, id, params, crate::cleanup::cleanup).await?,
        DISCARD_RELEASE => operation(connection, id, params, crate::cleanup::discard).await?,
        SERVER_FACTS => {
            environment_operation(connection, id, params, login_env, crate::facts::read).await?;
        }
        UNPACK_RELEASE => operation(connection, id, params, crate::unpack::unpack).await?,
        PREPARE_PROJECT => operation(connection, id, params, crate::project::prepare).await?,
        CREATE_APP_DIR => operation(connection, id, params, crate::host::create_app_dir).await?,
        INSTALL_UNIT => operation(connection, id, params, crate::unit::install).await?,
        RETIRE_PROCESS => {
            environment_operation(connection, id, params, login_env, crate::retire::retire).await?;
        }
        STATIC_STATUS => operation(connection, id, params, crate::host::static_status).await?,
        SWITCH_RELEASE => operation(connection, id, params, crate::project::switch).await?,
        HASH_CURRENT => {
            operation(connection, id, params, |asked: HashCurrent| async move {
                crate::files::hash_current(&asked).await
            })
            .await?;
        }
        _ => {}
    }
    Ok(())
}

/// Service status and control requests.
async fn service(
    connection: &Handle,
    id: Id,
    method: &str,
    params: Value,
    login_env: &crate::login_env::LoginEnv,
) -> Result<()> {
    match method {
        SERVICE_STATUS => {
            environment_operation(connection, id, params, login_env, crate::service::status)
                .await?;
        }
        SERVICE_CONTROL => match serde_json::from_value(params) {
            Ok(asked) => {
                let env = login_env.clone();
                let handle = connection.clone();
                match crate::service::control(env, asked, handle).await {
                    Ok(result) => connection.answer(id, &result)?,
                    Err(err) => connection.answer_error(
                        id,
                        ErrorObject::new(code::INTERNAL_ERROR, format!("{err:#}")),
                    )?,
                }
            }
            Err(err) => {
                connection
                    .answer_error(id, ErrorObject::new(code::INVALID_PARAMS, err.to_string()))?;
            }
        },
        _ => {}
    }
    Ok(())
}

/// Log following and stopping requests.
async fn log_requests(
    connection: &Handle,
    id: Id,
    method: &str,
    params: Value,
    login_env: &crate::login_env::LoginEnv,
    logs: &crate::logs::Logs,
) -> Result<()> {
    match method {
        LOGS_FOLLOW => match serde_json::from_value(params) {
            Ok(asked) => match logs.follow(connection, login_env, &asked) {
                Ok(result) => connection.answer(id, &result)?,
                Err(err) => connection.answer_error(
                    id,
                    ErrorObject::new(code::INTERNAL_ERROR, format!("{err:#}")),
                )?,
            },
            Err(err) => {
                connection
                    .answer_error(id, ErrorObject::new(code::INVALID_PARAMS, err.to_string()))?;
            }
        },
        LOGS_STOP => {
            operation(
                connection,
                id,
                params,
                |asked: shipdeck_protocol::message::agent::AgentLogsStop| async move {
                    logs.stop(asked);
                    Ok(shipdeck_protocol::message::agent::AgentOk {})
                },
            )
            .await?;
        }
        _ => {}
    }
    Ok(())
}

/// Long-running command start and lease requests.
async fn command_requests(
    connection: &Handle,
    id: Id,
    method: &str,
    params: Value,
    login_env: &crate::login_env::LoginEnv,
    commands: &crate::run_command::RunCommands,
) -> Result<()> {
    match method {
        RUN_COMMAND => match serde_json::from_value::<AgentRunCommand>(params) {
            Ok(asked) => match commands.start(connection, login_env, &asked) {
                Ok(result) => connection.answer(id, &result)?,
                Err(err) => connection.answer_error(
                    id,
                    ErrorObject::new(code::INTERNAL_ERROR, format!("{err:#}")),
                )?,
            },
            Err(err) => {
                connection
                    .answer_error(id, ErrorObject::new(code::INVALID_PARAMS, err.to_string()))?;
            }
        },
        COMMAND_LEASE => {
            operation(
                connection,
                id,
                params,
                |asked: AgentCommandLease| async move { crate::run_command::lease(&asked.root) },
            )
            .await?;
        }
        _ => {}
    }
    Ok(())
}

/// Checks the upload's token against the connection's lock, then reserves it.
async fn upload(
    connection: &Handle,
    id: Id,
    params: Value,
    locks: &crate::locks::ProjectLocks,
) -> Result<()> {
    if let Ok(asked) =
        serde_json::from_value::<shipdeck_protocol::message::agent::UploadPrepare>(params.clone())
        && locks.token(&asked.root) != Some(asked.lock_token)
    {
        connection.answer_error(
            id,
            ErrorObject::new(
                code::BUSY,
                "the upload does not belong to this project lock",
            ),
        )?;
        return Ok(());
    }
    operation(connection, id, params, crate::transfer::prepare_recorded).await?;
    Ok(())
}

/// Answers `false` when a change was refused because the lock is not held.
fn mutation_allowed(
    connection: &Handle,
    locks: &crate::locks::ProjectLocks,
    id: &Id,
    method: &str,
    params: &Value,
) -> Result<bool> {
    let Some(root) = mutation_root(method, params) else {
        return Ok(true);
    };
    if locks.holds(root) {
        return Ok(true);
    }
    connection.answer_error(
        id.clone(),
        ErrorObject::new(
            code::BUSY,
            "the project lock is not held; lock the project before changing it",
        ),
    )?;
    Ok(false)
}

/// The root a mutating request names; read-only methods return `None`.
fn mutation_root<'a>(method: &str, params: &'a Value) -> Option<&'a str> {
    match method {
        SERVICE_CONTROL => params
            .get("service")
            .and_then(|service| service.get("root"))
            .and_then(Value::as_str),
        PREPARE_PROJECT | UNPACK_RELEASE | SWITCH_RELEASE | LINK_SHARED | BACKUP_CREATE
        | BACKUP_RESTORE | CLEANUP_WORK | DISCARD_RELEASE | RELEASE_DROP | UPLOAD_PREPARE
        | INSTALL_UNIT | RETIRE_PROCESS => params.get("root").and_then(Value::as_str),
        _ => None,
    }
}

fn lock_operation(
    connection: &Handle,
    locks: &mut crate::locks::ProjectLocks,
    id: Id,
    params: Value,
    acquire: bool,
) -> Result<()> {
    match serde_json::from_value::<ProjectLock>(params) {
        Ok(request) => {
            let result = if acquire {
                locks.acquire(&request)
            } else {
                locks.release(&request)
            };
            match result {
                Ok(answer) => connection.answer(id, &answer)?,
                Err(err) => {
                    connection
                        .answer_error(id, ErrorObject::new(code::BUSY, format!("{err:#}")))?;
                }
            }
        }
        Err(err) => {
            connection.answer_error(id, ErrorObject::new(code::INVALID_PARAMS, err.to_string()))?;
        }
    }
    Ok(())
}

fn hello(
    connection: &Handle,
    id: Id,
    params: Value,
    login_env: &crate::login_env::LoginEnv,
) -> Result<bool> {
    match serde_json::from_value::<AgentHello>(params) {
        Ok(asked) if asked.protocol == PROTOCOL => {
            login_env.set_shell_env(asked.shell_env);
            connection.answer(
                id,
                &AgentHelloResult {
                    protocol: PROTOCOL,
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    os: std::env::consts::OS.to_string(),
                    arch: std::env::consts::ARCH.to_string(),
                },
            )?;
        }
        Ok(asked) => {
            connection.answer_error(
                id,
                ErrorObject::new(
                    code::PROTOCOL_VERSION,
                    format!(
                        "this agent speaks protocol {PROTOCOL}, and the engine speaks {}",
                        asked.protocol
                    ),
                ),
            )?;
            return Ok(true);
        }
        Err(err) => {
            connection.answer_error(id, ErrorObject::new(code::INVALID_PARAMS, err.to_string()))?;
        }
    }
    Ok(false)
}

async fn operation<P, R, F, Fut>(connection: &Handle, id: Id, params: Value, work: F) -> Result<()>
where
    P: DeserializeOwned,
    R: Serialize,
    F: FnOnce(P) -> Fut,
    Fut: Future<Output = Result<R>>,
{
    match serde_json::from_value(params) {
        Ok(asked) => match work(asked).await {
            Ok(result) => connection.answer(id, &result)?,
            Err(err) => connection.answer_error(
                id,
                ErrorObject::new(code::INTERNAL_ERROR, format!("{err:#}")),
            )?,
        },
        Err(err) => {
            connection.answer_error(id, ErrorObject::new(code::INVALID_PARAMS, err.to_string()))?;
        }
    }
    Ok(())
}

async fn environment_operation<P, R, F, Fut>(
    connection: &Handle,
    id: Id,
    params: Value,
    login_env: &crate::login_env::LoginEnv,
    work: F,
) -> Result<()>
where
    P: DeserializeOwned,
    R: Serialize,
    F: Fn(crate::login_env::LoginEnv, P) -> Fut,
    Fut: Future<Output = Result<R>>,
{
    let env = login_env.clone();
    operation(connection, id, params, move |asked| {
        work(env.clone(), asked)
    })
    .await
}
