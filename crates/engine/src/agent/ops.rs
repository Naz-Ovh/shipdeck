//! Typed agent operations the engine uses beside the older SSH scripts.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::{Context, Result, bail};

use shipdeck_protocol::message::agent::{
    AgentBackupCreate, AgentBackupCreated, AgentBackupRestore, AgentCleaned, AgentCleanupWork,
    AgentCommandEnded, AgentCommandLease, AgentCommandLeaseStatus, AgentCommandLine,
    AgentCommandStream, AgentDiscard, AgentDropRequest, AgentEventAppend, AgentEventSaved,
    AgentEvents, AgentEventsAfter, AgentEventsRecent, AgentLinkShared, AgentLogsFollow,
    AgentLogsStop, AgentLogsView, AgentOk, AgentReleaseContents, AgentReleaseContentsRequest,
    AgentReleaseFile, AgentReleaseFilesRequest, AgentReleaseRead, AgentReleaseReadRequest,
    AgentReleases, AgentReleasesRequest, AgentRunCommand, AgentRunView, AgentService,
    AgentServiceAction, AgentServiceControl, AgentServiceEnded, AgentServiceLine, AgentStatus,
    BACKUP_CREATE, BACKUP_RESTORE, CLEANUP_WORK, COMMAND_ENDED, COMMAND_LEASE, COMMAND_LINE,
    DISCARD_RELEASE, EVENT_APPEND, EVENTS_AFTER, EVENTS_RECENT, LINK_SHARED, LOGS_FOLLOW,
    LOGS_STOP, RELEASE_CONTENTS, RELEASE_DROP, RELEASE_FILES, RELEASE_READ_FILE, RELEASES_LIST,
    RUN_COMMAND, SERVICE_CONTROL, SERVICE_ENDED, SERVICE_LINE, SERVICE_STATUS,
};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use super::Agent;

/// Something the agent reports about one followed log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentLogEvent {
    Line(String),
    Ended {
        code: Option<u32>,
        error: Option<String>,
    },
}

/// Something the agent reports about one running command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentCommandEvent {
    Line {
        stream: AgentCommandStream,
        line: String,
    },
    Ended {
        code: Option<u32>,
        error: Option<String>,
    },
}

/// The receivers and early notifications of one agent's running commands.
#[derive(Clone, Default)]
pub(super) struct CommandRuns {
    inner: Arc<Mutex<CommandRunsInner>>,
}

#[derive(Default)]
struct CommandRunsInner {
    closed: bool,
    senders: HashMap<u64, UnboundedSender<AgentCommandEvent>>,
    pending: HashMap<u64, Vec<AgentCommandEvent>>,
}

impl CommandRuns {
    fn lock(&self) -> MutexGuard<'_, CommandRunsInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Delivers an event to its receiver, or keeps it until one waits.
    fn deliver(&self, run: u64, event: AgentCommandEvent) {
        let mut inner = self.lock();
        if inner.closed {
            return;
        }
        if let Some(sender) = inner.senders.get(&run) {
            let ended = matches!(event, AgentCommandEvent::Ended { .. });
            let sent = sender.send(event).is_ok();
            if !sent || ended {
                inner.senders.remove(&run);
            }
        } else {
            inner.pending.entry(run).or_default().push(event);
        }
    }

    /// Registers a receiver and sends anything that arrived before it waited.
    pub(super) fn subscribe(&self, run: u64, sender: UnboundedSender<AgentCommandEvent>) {
        let mut inner = self.lock();
        if inner.closed {
            return;
        }
        let mut ended = false;
        if let Some(pending) = inner.pending.remove(&run) {
            for event in pending {
                if matches!(event, AgentCommandEvent::Ended { .. }) {
                    ended = true;
                }
                if sender.send(event).is_err() {
                    ended = true;
                    break;
                }
            }
        }
        if !ended {
            inner.senders.insert(run, sender);
        }
    }

    /// Ends every open command receiver and refuses new subscriptions.
    pub(super) fn close(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        inner.senders.clear();
        inner.pending.clear();
    }
}

/// One event from a streaming service change.
pub(super) enum ServiceEvent {
    Line {
        stream: AgentCommandStream,
        line: String,
    },
    Ended,
}

/// The receivers of this connection's streaming service changes.
#[derive(Clone, Default)]
pub(super) struct ServiceLines {
    inner: Arc<Mutex<ServiceLinesInner>>,
}

#[derive(Default)]
struct ServiceLinesInner {
    next: u64,
    closed: bool,
    senders: HashMap<u64, UnboundedSender<ServiceEvent>>,
}

impl ServiceLines {
    fn lock(&self) -> MutexGuard<'_, ServiceLinesInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open(&self) -> Result<(u64, UnboundedReceiver<ServiceEvent>)> {
        let mut inner = self.lock();
        if inner.closed {
            bail!("the agent connection ended");
        }
        inner.next = inner
            .next
            .checked_add(1)
            .context("service view ids exhausted")?;
        let view = inner.next;
        let (sender, receiver) = mpsc::unbounded_channel();
        inner.senders.insert(view, sender);
        Ok((view, receiver))
    }

    fn remove(&self, view: u64) {
        self.lock().senders.remove(&view);
    }

    fn deliver_line(&self, view: u64, stream: AgentCommandStream, line: String) {
        let inner = self.lock();
        if let Some(sender) = inner.senders.get(&view) {
            let _ = sender.send(ServiceEvent::Line { stream, line });
        }
    }

    fn deliver_ended(&self, view: u64) {
        let inner = self.lock();
        if let Some(sender) = inner.senders.get(&view) {
            let _ = sender.send(ServiceEvent::Ended);
        }
    }

    pub(super) fn close(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        inner.senders.clear();
    }
}

impl Agent {
    /// Reads the service's live state through the agent.
    ///
    /// # Errors
    /// Returns an error if the agent cannot run the service tools.
    pub async fn service_status(&self, service: &AgentService) -> Result<AgentStatus> {
        self.handle
            .request(SERVICE_STATUS, service)
            .await
            .context("reading the service state")
    }

    /// Stops, starts or restarts the service through the agent.
    ///
    /// # Errors
    /// Returns an error if the service tools refuse the change.
    pub async fn service_control(
        &self,
        service: &AgentService,
        action: AgentServiceAction,
    ) -> Result<()> {
        let _: AgentOk = self
            .handle
            .request(
                SERVICE_CONTROL,
                &AgentServiceControl {
                    service: service.clone(),
                    action,
                    view: None,
                },
            )
            .await
            .context("changing the service")?;
        Ok(())
    }

    /// Stops, starts or restarts the service, handing each output line to
    /// `on_line` as it arrives.
    ///
    /// # Errors
    /// Returns an error if the service tools refuse the change or the
    /// connection ends first.
    pub async fn service_control_stream(
        &self,
        service: &AgentService,
        action: AgentServiceAction,
        mut on_line: impl FnMut(AgentCommandStream, &str),
    ) -> Result<()> {
        let (view, mut lines) = self.services.open()?;
        let asked = AgentServiceControl {
            service: service.clone(),
            action,
            view: Some(view),
        };
        let request = self.handle.request::<_, AgentOk>(SERVICE_CONTROL, &asked);
        tokio::pin!(request);
        let mut result = None;
        let mut ended = false;
        loop {
            tokio::select! {
                answer = &mut request, if result.is_none() => {
                    result = Some(
                        answer
                            .map(|_| ())
                            .context("changing the service"),
                    );
                }
                event = lines.recv(), if !ended => match event {
                    Some(ServiceEvent::Line { stream, line }) => on_line(stream, &line),
                    Some(ServiceEvent::Ended) => ended = true,
                    None => {
                        self.services.remove(view);
                        bail!("the agent connection ended while changing the service");
                    }
                },
            }
            if ended && let Some(result) = result {
                self.services.remove(view);
                return result;
            }
        }
    }

    /// Lists the releases and backups in one deployment folder.
    ///
    /// # Errors
    /// Returns an error if the folder or its entries cannot be read.
    pub async fn list_releases(&self, root: &str) -> Result<AgentReleases> {
        self.handle
            .request(
                RELEASES_LIST,
                &AgentReleasesRequest {
                    root: root.to_string(),
                },
            )
            .await
            .context("listing releases")
    }

    /// Lists every path of one release, without following links.
    ///
    /// # Errors
    /// Returns an error if the release cannot be read.
    pub async fn release_files(&self, root: &str, release: &str) -> Result<Vec<AgentReleaseFile>> {
        let answer: shipdeck_protocol::message::agent::AgentReleaseFiles = self
            .handle
            .request(
                RELEASE_FILES,
                &AgentReleaseFilesRequest {
                    root: root.to_string(),
                    release: release.to_string(),
                },
            )
            .await
            .context("listing release files")?;
        Ok(answer.files)
    }

    /// Lists a release folder or its backup through the agent.
    ///
    /// # Errors
    /// Returns an error if the release cannot be read.
    pub async fn release_contents(
        &self,
        root: &str,
        release: &str,
        backup: bool,
    ) -> Result<AgentReleaseContents> {
        self.handle
            .request(
                RELEASE_CONTENTS,
                &AgentReleaseContentsRequest {
                    root: root.to_string(),
                    release: release.to_string(),
                    backup,
                },
            )
            .await
            .context("reading release contents")
    }

    /// Reads the start of one release file through the agent.
    ///
    /// # Errors
    /// Returns an error if the file cannot be read.
    pub async fn read_release_file(
        &self,
        root: &str,
        release: &str,
        backup: bool,
        path: &str,
        cap: u64,
    ) -> Result<AgentReleaseRead> {
        self.handle
            .request(
                RELEASE_READ_FILE,
                &AgentReleaseReadRequest {
                    root: root.to_string(),
                    release: release.to_string(),
                    backup,
                    path: path.to_string(),
                    cap,
                },
            )
            .await
            .context("reading a release file")
    }

    /// Removes one opened release or one backup through the agent.
    ///
    /// # Errors
    /// Returns an error if the release or backup cannot be removed.
    pub async fn drop_release(
        &self,
        root: &str,
        release: &str,
        open: bool,
        backup: bool,
    ) -> Result<()> {
        let _: AgentOk = self
            .handle
            .request(
                RELEASE_DROP,
                &AgentDropRequest {
                    root: root.to_string(),
                    release: release.to_string(),
                    open,
                    backup,
                },
            )
            .await
            .context("removing a kept release")?;
        Ok(())
    }

    /// Links each shared folder into a prepared release.
    ///
    /// # Errors
    /// Returns an error if a link already exists or cannot be made.
    pub async fn link_shared(&self, root: &str, release: &str, shared: &[String]) -> Result<()> {
        let _: AgentOk = self
            .handle
            .request(
                LINK_SHARED,
                &AgentLinkShared {
                    root: root.to_string(),
                    release: release.to_string(),
                    shared: shared.to_vec(),
                },
            )
            .await
            .context("linking shared folders")?;
        Ok(())
    }

    /// Packs the chosen release paths into its backup.
    ///
    /// # Errors
    /// Returns an error if the backup cannot be written.
    pub async fn create_backup(&self, root: &str, release: &str, paths: &[String]) -> Result<u64> {
        let answer: AgentBackupCreated = self
            .handle
            .request(
                BACKUP_CREATE,
                &AgentBackupCreate {
                    root: root.to_string(),
                    release: release.to_string(),
                    paths: paths.to_vec(),
                },
            )
            .await
            .context("packing the backup")?;
        Ok(answer.bytes)
    }

    /// Unpacks a release's backup beside it.
    ///
    /// # Errors
    /// Returns an error if the backup cannot be unpacked.
    pub async fn restore_backup(&self, root: &str, release: &str) -> Result<()> {
        let _: AgentOk = self
            .handle
            .request(
                BACKUP_RESTORE,
                &AgentBackupRestore {
                    root: root.to_string(),
                    release: release.to_string(),
                },
            )
            .await
            .context("restoring the backup")?;
        Ok(())
    }

    /// Removes the artifacts the owner approved.
    ///
    /// # Errors
    /// Returns an error if any path is not an approved artifact.
    pub async fn cleanup_work(&self, root: &str, artifacts: &[String]) -> Result<Vec<String>> {
        let answer: AgentCleaned = self
            .handle
            .request(
                CLEANUP_WORK,
                &AgentCleanupWork {
                    root: root.to_string(),
                    artifacts: artifacts.to_vec(),
                },
            )
            .await
            .context("cleaning unfinished files")?;
        Ok(answer.removed)
    }

    /// Removes one failed release and what was sent to make it.
    ///
    /// # Errors
    /// Returns an error if the release name is unsafe or removal fails.
    pub async fn discard_release(&self, root: &str, release: &str) -> Result<()> {
        let _: AgentOk = self
            .handle
            .request(
                DISCARD_RELEASE,
                &AgentDiscard {
                    root: root.to_string(),
                    release: release.to_string(),
                },
            )
            .await
            .context("removing the failed release")?;
        Ok(())
    }

    /// Saves one numbered event for a project.
    ///
    /// # Errors
    /// Returns an error if the event database refuses it.
    pub async fn record_event(
        &self,
        project: &str,
        operation: &str,
        kind: &str,
        detail: &str,
    ) -> Result<i64> {
        let saved: AgentEventSaved = self
            .handle
            .request(
                EVENT_APPEND,
                &AgentEventAppend {
                    project: project.to_string(),
                    operation: operation.to_string(),
                    kind: kind.to_string(),
                    detail: detail.to_string(),
                },
            )
            .await
            .context("saving an event")?;
        Ok(saved.sequence)
    }

    /// Reads a page of events after a sequence, for one project or all.
    ///
    /// # Errors
    /// Returns an error if the event database cannot be read.
    pub async fn events_after(
        &self,
        project: Option<&str>,
        sequence: i64,
        limit: u32,
    ) -> Result<AgentEvents> {
        self.handle
            .request(
                EVENTS_AFTER,
                &AgentEventsAfter {
                    project: project.map(str::to_string),
                    sequence,
                    limit,
                },
            )
            .await
            .context("reading agent events")
    }

    /// The newest events of one project, oldest first.
    ///
    /// # Errors
    /// Returns an error if the event database cannot be read.
    pub async fn recent_events(&self, project: &str, limit: u32) -> Result<AgentEvents> {
        self.handle
            .request(
                EVENTS_RECENT,
                &AgentEventsRecent {
                    project: project.to_string(),
                    limit,
                },
            )
            .await
            .context("reading recent events")
    }

    /// Starts following a service's log through the agent.
    ///
    /// # Errors
    /// Returns an error if the agent cannot start the log command.
    pub async fn open_log(
        &self,
        service: &AgentService,
        lines: u32,
    ) -> Result<(u64, UnboundedReceiver<AgentLogEvent>)> {
        self.open_log_mode(service, lines, true).await
    }

    /// Reads the service's last lines without following, through the agent.
    ///
    /// # Errors
    /// Returns an error if the log command cannot run or the connection ends.
    pub async fn recent_logs(&self, service: &AgentService, lines: u32) -> Result<Vec<String>> {
        let (_, mut events) = self.open_log_mode(service, lines, false).await?;
        let mut collected = Vec::new();
        loop {
            match events.recv().await {
                Some(AgentLogEvent::Line(line)) => collected.push(line),
                Some(AgentLogEvent::Ended { error, .. }) => {
                    if let Some(error) = error {
                        bail!("{error}");
                    }
                    return Ok(collected);
                }
                None => bail!("the agent connection ended while reading the service log"),
            }
        }
    }

    async fn open_log_mode(
        &self,
        service: &AgentService,
        lines: u32,
        follow: bool,
    ) -> Result<(u64, UnboundedReceiver<AgentLogEvent>)> {
        let view: AgentLogsView = self
            .handle
            .request(
                LOGS_FOLLOW,
                &AgentLogsFollow {
                    service: service.clone(),
                    lines,
                    follow,
                },
            )
            .await
            .context("starting the service log")?;
        let (sender, receiver) = mpsc::unbounded_channel();
        self.logs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(view.view, sender);
        Ok((view.view, receiver))
    }

    /// Stops one followed log.
    pub async fn stop_log(&self, view: u64) {
        let _ = self
            .handle
            .request::<_, AgentOk>(LOGS_STOP, &AgentLogsStop { view })
            .await;
    }

    /// Checks whether a deploy-file command still holds this project's lease.
    ///
    /// # Errors
    /// Returns an error when the agent cannot read the lease file.
    pub async fn command_lease(&self, root: &str) -> Result<bool> {
        let answer: AgentCommandLeaseStatus = self
            .handle
            .request(
                COMMAND_LEASE,
                &AgentCommandLease {
                    root: root.to_string(),
                },
            )
            .await
            .context("checking for a running server command")?;
        Ok(answer.active)
    }

    /// Starts one deploy-file command through the agent.
    ///
    /// # Errors
    /// Returns an error when the agent refuses or cannot start the command.
    pub async fn open_command(
        &self,
        command: &AgentRunCommand,
    ) -> Result<(u64, UnboundedReceiver<AgentCommandEvent>)> {
        let run: AgentRunView = self
            .handle
            .request(RUN_COMMAND, command)
            .await
            .context("starting the server command")?;
        let (sender, receiver) = mpsc::unbounded_channel();
        self.commands.subscribe(run.run, sender);
        Ok((run.run, receiver))
    }
}

/// Delivers one log notification to the receiver that follows it.
pub(super) fn deliver_log(
    logs: &super::session::LogViews,
    method: &str,
    params: &serde_json::Value,
) {
    match method {
        shipdeck_protocol::message::agent::LOGS_LINE => {
            if let Ok(line) = serde_json::from_value::<
                shipdeck_protocol::message::agent::AgentLogLine,
            >(params.clone())
            {
                let logs = logs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(sender) = logs.get(&line.view) {
                    let _ = sender.send(AgentLogEvent::Line(line.line));
                }
            }
        }
        shipdeck_protocol::message::agent::LOGS_ENDED => {
            if let Ok(ended) = serde_json::from_value::<
                shipdeck_protocol::message::agent::AgentLogsEnded,
            >(params.clone())
            {
                let sender = logs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&ended.view);
                if let Some(sender) = sender {
                    let _ = sender.send(AgentLogEvent::Ended {
                        code: ended.code,
                        error: ended.error,
                    });
                }
            }
        }
        _ => {}
    }
}

/// Delivers one service-line notification to the stream that asked for it.
pub(super) fn deliver_service_line(lines: &ServiceLines, method: &str, params: &serde_json::Value) {
    match method {
        SERVICE_LINE => {
            if let Ok(line) = serde_json::from_value::<AgentServiceLine>(params.clone()) {
                lines.deliver_line(line.view, line.stream, line.line);
            }
        }
        SERVICE_ENDED => {
            if let Ok(ended) = serde_json::from_value::<AgentServiceEnded>(params.clone()) {
                lines.deliver_ended(ended.view);
            }
        }
        _ => {}
    }
}

/// Delivers one command notification to the receiver that follows it.
pub(super) fn deliver_command(runs: &CommandRuns, method: &str, params: &serde_json::Value) {
    match method {
        COMMAND_LINE => {
            if let Ok(line) = serde_json::from_value::<AgentCommandLine>(params.clone()) {
                runs.deliver(
                    line.run,
                    AgentCommandEvent::Line {
                        stream: line.stream,
                        line: line.line,
                    },
                );
            }
        }
        COMMAND_ENDED => {
            if let Ok(ended) = serde_json::from_value::<AgentCommandEnded>(params.clone()) {
                runs.deliver(
                    ended.run,
                    AgentCommandEvent::Ended {
                        code: ended.code,
                        error: ended.error,
                    },
                );
            }
        }
        _ => {}
    }
}
