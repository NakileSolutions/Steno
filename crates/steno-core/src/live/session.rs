//! Session lifecycle: sidecar process, meeting creation, start and end.

use super::post_meeting::diarize_file;
use super::*;
use crate::model::JobKind;

impl Session {
    pub(super) async fn run(&mut self, mut cmds: mpsc::UnboundedReceiver<LiveCmd>) {
        // The sidecar first: a meeting left live by a crash is then diarized from its recording.
        self.start_sidecar().await;
        self.close_stale_if_idle().await;
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                c = cmds.recv() => match c {
                    Some(LiveCmd::Shutdown) | None => break,
                    Some(c) => self.on_cmd(c).await,
                },
                ev = recv_opt(&mut self.events) => match ev {
                    Some(ev) => self.on_event(ev).await,
                    None => self.on_sidecar_exit(),
                },
                _ = tick.tick() => self.on_tick().await,
            }
        }
        if self.meeting.is_some() {
            let _ = self.end_meeting().await;
        }
        if let Some(sc) = self.sidecar.take() {
            sc.shutdown().await;
        }
    }

    /// Closes the meeting left live by a crash when one is due and this session records none
    /// (the meeting it records is not stale, and would hide the older one).
    pub(super) async fn close_stale_if_idle(&mut self) {
        if !self.close_stale || self.meeting.is_some() {
            return;
        }
        self.close_stale = false;
        if let Err(e) = self.close_stale_meeting().await {
            tracing::warn!("recovery of the meeting left live by a crash failed: {e:#}");
        }
    }

    /// Closes the meeting left live by a crash, a forced quit or a power loss at its last
    /// sentence, with its recordings finalized, then queues its end-of-meeting processing.
    async fn close_stale_meeting(&self) -> Result<()> {
        let Some(m) = self.inner.db.live_meeting()? else { return Ok(()) };
        if let Some(dir) = crate::paths::meeting_subdir(&crate::paths::cache_dir(), &m.id).filter(|d| d.is_dir())
            && let Err(e) = tokio::task::spawn_blocking(move || recording::repair_interrupted_recordings(&dir)).await
        {
            tracing::warn!("recordings of meeting {} not repaired: {e}", m.id);
        }
        let last_ts = self.inner.db.last_segment_ts(&m.id)?;
        let ended_at = stale_meeting_end(&m.started_at, last_ts.as_deref(), self.inner.db.max_segment_end_s(&m.id)?);
        self.inner.db.end_meeting(&m.id, &ended_at)?;
        tracing::info!("meeting {} left live closed at {ended_at}", m.id);
        if let Err(e) = self.after_end(&m, false) {
            tracing::warn!("meeting {} closed at {ended_at}, but its processing was not queued: {e:#}", m.id);
        }
        Ok(())
    }

    pub(super) async fn start_sidecar(&mut self) {
        let Some(spec) = self.inner.sidecar_spec.clone() else {
            self.inner.set_live_state(|s| s.sidecar = "missing".into());
            return;
        };
        self.inner.set_live_state(|s| s.sidecar = "starting".into());
        match SidecarProcess::spawn(&spec.program, &spec.args) {
            Ok((p, rx)) => {
                self.sidecar = Some(p);
                self.events = Some(rx);
                let failure = self.capture_failure.clone();
                self.inner.set_live_state(|s| {
                    s.sidecar = "running".into();
                    s.last_error = failure;
                });
                self.send_watch();
                self.input_device = self.inner.settings().audio.input_device;
                // Reprise d'une capture interrompue.
                if self.capturing
                    && let Err(e) = self.send_start().await
                {
                    let message = self.inner.tr("Reprise de l'enregistrement impossible", "Cannot resume recording");
                    self.inner.set_live_state(|s| s.last_error = Some(format!("{message}: {e:#}")));
                }
                if self.mic_muted {
                    self.send(SidecarCommand::Mute { on: true });
                }
                if self.capturing && self.paused {
                    self.send(SidecarCommand::Pause);
                }
            }
            Err(e) => {
                let missing = !std::path::Path::new(&spec.program).exists() && crate::paths::resolve_program(&spec.program).is_err();
                self.inner.set_live_state(|s| {
                    s.sidecar = if missing { "missing".into() } else { "error".into() };
                    s.last_error = Some(format!("{e:#}"));
                });
                if !missing {
                    self.restart_at = Some(Instant::now() + self.backoff);
                    self.backoff = (self.backoff * 2).min(Duration::from_secs(60));
                }
            }
        }
    }

    pub(super) fn send(&self, cmd: SidecarCommand) -> bool {
        match &self.sidecar {
            Some(s) => {
                s.send(cmd);
                true
            }
            None => false,
        }
    }

    async fn send_start(&mut self) -> Result<()> {
        if self.sidecar.is_none() {
            return Ok(());
        }
        let s = self.inner.settings();
        let Some(m) = &self.meeting else { return Ok(()) };
        let mut vocab = vec![s.voice.wake_word.clone()];
        vocab.extend(s.audio.vocabulary.iter().cloned());
        let dir = crate::paths::cache_dir().join(&m.id);
        let (resume_dir, last_end) = (dir.clone(), self.t_max);
        let lang = self.inner.lang();
        self.t_offset = tokio::task::spawn_blocking(move || {
            crate::paths::create_private_dir(&resume_dir)?;
            recording::prepare_resume(&resume_dir, last_end, lang)
        })
        .await
        .with_context(|| self.inner.tr("préparation de l'enregistrement", "prepare recording task"))??;
        self.accepting_segments = false;
        // Son capté : celui de l'app de l'appel ; sans appel connu, toutes les apps surveillées ;
        // en présentiel, aucune app (micro seul).
        let room = m.in_person();
        let apps = if room { vec![] } else { m.call_app.clone().into_iter().collect() };
        self.send(SidecarCommand::Start {
            vocabulary: vocab,
            silence_ms: s.audio.silence_ms,
            keep_audio: true,
            audio_dir: dir.display().to_string(),
            apps,
            input_device: s.audio.input_device.clone(),
            room,
            language: crate::report::meeting_language(&self.inner, m)?.unwrap_or_else(|| s.live_language()),
        });
        Ok(())
    }

    /// Commande vocale détectée : signal discret joué par le sidecar sur la sortie choisie
    /// (jamais dans le son de l'appel) ; sans sidecar, l'app peut le jouer elle-même.
    pub(super) fn signal_command(&self) {
        let s = self.inner.settings();
        let mut played = false;
        if s.voice.feedback != "none" && self.sidecar.is_some() {
            let device = match (s.voice.feedback.as_str(), &s.voice.feedback_device) {
                (_, Some(d)) => Some(Some(d.clone())),
                // « Casque uniquement » sans sortie choisie : la sortie par défaut si c'est un casque.
                ("headset", None) => headset_default(&self.inner.audio_devices.lock().unwrap_or_else(|e| e.into_inner())).map(Some),
                _ => Some(None),
            };
            if let Some(device) = device {
                self.send(SidecarCommand::Play { sound: "detect".into(), device });
            }
            played = true;
        }
        self.inner.emit(CoreEvent::CommandDetected { played });
    }

    /// Envoie au sidecar la liste des apps de visio à surveiller.
    pub(super) fn send_watch(&self) {
        self.send(SidecarCommand::Watch { apps: watch_list(&self.inner.settings().audio) });
    }

    pub(super) fn current_call(&self) -> Option<&(String, Option<String>)> {
        self.calls.last()
    }

    pub(super) fn publish_call_state(&self) {
        let s = self.inner.settings();
        let st = match self.current_call() {
            Some((app, title)) => crate::events::CallState {
                active: true,
                app: Some(app.clone()),
                app_name: Some(s.audio.call_app(app).map(|a| a.name.clone()).unwrap_or_else(|| app.clone())),
                title: title.clone(),
            },
            None => crate::events::CallState::default(),
        };
        self.inner.set_live_state(|l| l.call = st);
    }

    pub(super) fn title_excluded(&self, title: Option<&str>) -> bool {
        title.is_some_and(|t| self.inner.settings().privacy.title_excluded(t))
    }

    pub(super) async fn create_meeting(
        &mut self,
        title: Option<String>,
        source: &str,
        call_app: Option<String>,
        project_id: Option<i64>,
    ) -> Result<Meeting> {
        let s = self.inner.settings();
        let now = jiff::ZonedDateTime::now();
        let call_title = self.current_call().and_then(|c| c.1.clone()).or_else(|| title.clone());
        // Réunion prévue à cette heure-ci : on la reprend (contexte, documents, participants).
        // Not when the user typed another title: that is another meeting (#234).
        let due = self.inner.db.due_planned_meeting(&now, crate::planning::DUE_BEFORE, crate::planning::DUE_AFTER)?;
        if let Some(p) = due.filter(|p| source != "user" || title.as_deref().is_none_or(|t| same_meeting_title(t, p.title.as_deref()))) {
            let started = steno_protocol::iso8601(&now);
            // A planned meeting of a confidential project (or moved into one) is confidential, and so
            // are the one the user asked to keep so before it started and an excluded meeting
            // (Settings → Privacy).
            let confidential = self.next_confidential || self.title_excluded(p.title.as_deref());
            let withdrawn = self.inner.db.activate_planned(&p.id, &started, call_app.as_deref(), project_id, confidential)?;
            self.inner.settle(&withdrawn);
            let m = self.inner.db.get_meeting(&p.id)?.context("réunion prévue introuvable")?;
            // The id, not the title: steno.log ends up in bug reports.
            tracing::info!("planned meeting {} resumed", m.id);
            return self.begin_created(m, call_title).await;
        }
        let id = self.inner.db.new_meeting_id(&now, title.as_deref())?;
        let m = Meeting {
            id,
            title: Some(title.clone().unwrap_or_else(|| inferred_title(&now, s.lang()))),
            title_source: Some(if title.is_some() { source.to_string() } else { "inferred".into() }),
            started_at: steno_protocol::iso8601(&now),
            ended_at: None,
            status: "live".into(),
            // Réunion exclue (Réglages → Confidentialité) : écoute possible, mais aucune IA.
            confidential: self.next_confidential || self.title_excluded(title.as_deref()),
            agent_provider: None,
            agent_session_id: None,
            correlation: Some(s.correlation.mode),
            call_app,
            project_id,
        };
        self.inner.db.insert_meeting(&m)?;
        // Read again: a confidential project makes it confidential.
        let m = self.inner.db.get_meeting(&m.id)?.context("réunion introuvable")?;
        self.begin_created(m, call_title).await
    }

    /// Starts a meeting created as the user asked. "Confidential", ticked before listening, is only
    /// used up by a meeting that did start: it still holds for the next try.
    async fn begin_created(&mut self, m: Meeting, call_title: Option<String>) -> Result<Meeting> {
        let m = self.begin_meeting(m, Begin::New { call_title }).await?;
        self.next_confidential = false;
        Ok(m)
    }

    /// Resumes the meeting the user just stopped: the same meeting goes on, and what its end had
    /// queued or started is withdrawn, to run again over all of it at the next stop.
    ///
    /// # Errors
    ///
    /// Fails while listening, and when the meeting can no longer be resumed
    /// (`Inner::resumable_until`).
    pub(super) async fn resume_meeting(&mut self, id: &str) -> Result<Meeting> {
        if self.meeting.is_some() {
            bail!("une écoute est déjà en cours");
        }
        let m = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        if self.inner.resumable_until(&m)?.is_none() {
            bail!("cette réunion ne peut plus être reprise");
        }
        let t_max = self.inner.db.max_segment_end_s(id)?.unwrap_or(0.0).max(0.0);
        let said = self.inner.db.segments(id, true, true)?;
        let speaker_offset = said.iter().filter_map(|s| s.speaker.strip_prefix("Eux-")?.parse::<u32>().ok()).max().unwrap_or(0);
        let dir = crate::paths::meeting_subdir(&crate::paths::cache_dir(), id).context("identifiant de réunion invalide")?;
        let recorded = ["me.wav", "them.wav"].iter().any(|f| recording::has_readable_wav(&dir.join(f)));
        // The recording is gone (retention): what is appended starts after the silence standing for
        // the sentences already there, which are not transcribed again from it.
        if !recorded && t_max > 0.0 {
            crate::paths::create_private_dir(&dir)?;
            recording::mark_recorded_from(&dir, t_max)?;
        }
        // Live before the recording is touched: nothing deletes the audio of a live meeting.
        self.inner.db.reopen_meeting(id)?;
        // "Confidential", ticked before listening again, applies to what is about to be said.
        if self.next_confidential {
            match self.inner.db.change_confidentiality(id, true) {
                Ok(withdrawn) => self.inner.settle(&withdrawn),
                Err(e) => {
                    self.inner.db.restore_ended_meeting(id, m.ended_at.as_deref(), &m.status)?;
                    return Err(e);
                }
            }
        }
        let fresh = self.inner.db.get_meeting(id)?.context("réunion introuvable")?;
        let how = Begin::Resume { t_max, speaker_offset, ended_at: m.ended_at.clone(), status: m.status.clone() };
        let resumed = self.begin_meeting(fresh, how).await?;
        self.next_confidential = false;
        tracing::info!("meeting {id} resumed after its stop");
        Ok(resumed)
    }

    /// Démarre la capture pour une réunion (nouvelle, prévue ou reprise) ; pour une réunion qui
    /// commence, rattache les invités du calendrier en arrière-plan.
    async fn begin_meeting(&mut self, m: Meeting, how: Begin) -> Result<Meeting> {
        let (t_max, speaker_offset) = match &how {
            Begin::New { call_title } => {
                let inner = self.inner.clone();
                let (id, call_title) = (m.id.clone(), call_title.clone());
                self.inner.tasks.spawn(async move {
                    if let Err(e) = crate::planning::link_calendar(&inner, &id, call_title.as_deref()).await {
                        tracing::warn!("calendar event not linked to meeting {id}: {e:#}");
                    }
                });
                (0.0, 0)
            }
            // It keeps the event and the participants it had.
            Begin::Resume { t_max, speaker_offset, .. } => (*t_max, *speaker_offset),
        };
        self.clear_capture_failure();
        self.meeting = Some(m.clone());
        self.capturing = true;
        self.assembler = CommandAssembler::new();
        self.echo = EchoFilter::new();
        self.echo_ids.clear();
        self.t_offset = t_max;
        self.t_max = t_max;
        self.speaker_offset = speaker_offset;
        self.end_at = None;
        // A meeting always starts out of aside: the session's flag goes with the published one.
        self.aside = false;
        self.aside_flush_at = None;
        self.aside_buf.clear();
        if let Err(error) = self.send_start().await {
            // No Start was sent. Release the failed meeting so a later Start can
            // retry after the recording directory becomes writable again.
            self.capturing = false;
            self.accepting_segments = false;
            self.meeting = None;
            match how {
                Begin::New { .. } => {
                    self.inner.db.end_meeting(&m.id, &now_iso())?;
                    self.inner.db.set_meeting_status(&m.id, "error")?;
                }
                Begin::Resume { ended_at, status, .. } => self.inner.db.restore_ended_meeting(&m.id, ended_at.as_deref(), &status)?,
            }
            self.inner.emit(CoreEvent::MeetingsChanged);
            return Err(error);
        }
        // The capture runs from here on: what follows is best effort, so a database error cannot
        // leave a recording meeting reported as not started, with a stale live state.
        // A recording import running would compete with live transcription, which cannot be
        // redone: it is cancelled, without waiting for its sidecar to stop (#954).
        crate::recording_import::cancel_for_listening(&self.inner);
        // The window of the previous stop is no longer wanted, and no other meeting can be resumed
        // (a key left behind is harmless: nothing is resumable while a meeting is live, and the
        // next stop overwrites it).
        self.inner.stop_prompt.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Err(e) = self.inner.db.delete_runtime(crate::core::RESUMABLE) {
            tracing::warn!("resumable meeting not cleared after starting meeting {}: {e:#}", m.id);
        }
        if matches!(how, Begin::Resume { .. })
            && let Err(e) = self.inner.supersede_post_meeting_work(&m.id)
        {
            tracing::warn!("queued processing of resumed meeting {} not withdrawn: {e:#}", m.id);
        }
        // A new meeting keeps its audio when the settings say so, never a confidential one (D-004).
        if matches!(how, Begin::New { .. })
            && self.inner.settings().privacy.keep_meeting_audio
            && !m.confidential
            && let Err(e) = self.inner.db.keep_meeting_audio(&m.id)
        {
            tracing::warn!("meeting {} will not keep its audio: {e:#}", m.id);
        }
        let keep_audio = match self.inner.db.meeting_audio(&m.id) {
            Ok(row) => row.is_some(),
            Err(e) => {
                tracing::warn!("whether meeting {} keeps its audio is unknown: {e:#}", m.id);
                false
            }
        };
        let mc = m.clone();
        self.inner.set_live_state(|st| {
            st.state = "listening".into();
            st.meeting = Some(mc);
            st.aside = false;
            st.keep_audio = keep_audio;
        });
        self.inner.emit(CoreEvent::MeetingsChanged);
        if matches!(how, Begin::New { .. })
            && let Some(pid) = m.project_id
            && let Err(e) = crate::action_check::remind_overdue(&self.inner, pid)
        {
            tracing::warn!("overdue actions of project {pid} not reminded: {e:#}");
        }
        Ok(m)
    }

    /// The user stopped listening (window, menu bar, island, shortcut, voice): once the meeting
    /// has ended, the interface is asked to show the window offering context and the summary. A
    /// quit, a shutdown or a recovery ends the meeting with [`Session::end_meeting`] instead.
    pub(super) async fn stop_by_user(&mut self) -> Result<()> {
        self.user_stop = self.meeting.is_some();
        self.end_meeting().await
    }

    pub(super) async fn end_meeting(&mut self) -> Result<()> {
        self.end_meeting_with_timeout(Duration::from_secs(5)).await
    }

    pub(super) async fn end_meeting_with_timeout(&mut self, drain_timeout: Duration) -> Result<()> {
        if self.meeting.is_none() {
            return Ok(());
        }
        self.end_at = None;
        if self.send(SidecarCommand::Stop) {
            // Own the meeting until the sidecar drains. Commands, including the next
            // Start, stay queued while final segments are persisted to this meeting:
            // the UI shows `processing` and does not offer to start another one.
            self.ending = true;
            self.inner.set_live_state(|st| st.state = "processing".into());
            let deadline = tokio::time::Instant::now() + drain_timeout;
            loop {
                match tokio::time::timeout_at(deadline, recv_opt(&mut self.events)).await {
                    Ok(Some(SidecarEvent::State { state })) if state == "stopped" => break,
                    Ok(Some(event)) => self.on_event(event).await,
                    Ok(None) => {
                        self.on_sidecar_exit();
                        break;
                    }
                    Err(_) => {
                        // Without a drain boundary the process cannot be reused: it
                        // could still emit A's segments after B acknowledges Start.
                        self.retire_draining_sidecar().await;
                        break;
                    }
                }
            }
        }
        self.ending = false;
        self.capturing = false;
        self.accepting_segments = false;
        if let Some(a) = self.assembler.flush(&self.detector) {
            self.handle_assembled(a);
        }
        self.flush_aside();
        self.clear_capture_failure();
        let Some(m) = self.meeting.take() else { return Ok(()) };
        let ended = self.inner.db.end_meeting(&m.id, &now_iso());
        // Published even if the write failed: the session no longer holds the meeting, and a
        // state left `processing` would keep the UI's start button disabled.
        self.inner.set_live_state(|st| {
            st.state = "idle".into();
            st.meeting = None;
            st.aside = false;
            st.keep_audio = false;
            st.levels = Levels { me: -90.0, them: -90.0 };
        });
        ended?;
        self.aside = false;
        self.paused = false;
        // Réunion suivante : micro rétabli (comme dans l'app de visio).
        if self.mic_muted {
            self.mic_muted = false;
            self.send(SidecarCommand::Mute { on: false });
            self.inner.set_live_state(|s| s.mic_muted = false);
        }
        let by_user = std::mem::take(&mut self.user_stop);
        self.after_end(&m, by_user)?;
        Ok(())
    }

    async fn retire_draining_sidecar(&mut self) {
        if let Some(sidecar) = self.sidecar.take() {
            let shutdown = sidecar.shutdown();
            tokio::pin!(shutdown);
            let mut draining = true;
            loop {
                tokio::select! {
                    _ = &mut shutdown => break,
                    event = recv_opt(&mut self.events), if draining => {
                        match event {
                            Some(SidecarEvent::State { state }) if state == "stopped" => draining = false,
                            Some(event) => self.on_event(event).await,
                            None => draining = false,
                        }
                    }
                }
            }
            if draining {
                // Process exit can be observed before the stdout reader forwards its
                // last buffered lines. Keep A's ownership while that reader finishes.
                let deadline = tokio::time::Instant::now() + Duration::from_millis(250);
                while let Ok(Some(event)) = tokio::time::timeout_at(deadline, recv_opt(&mut self.events)).await {
                    if matches!(&event, SidecarEvent::State { state } if state == "stopped") {
                        break;
                    }
                    self.on_event(event).await;
                }
            }
        }
        self.on_sidecar_exit();
    }

    /// After the end: diarization, then the summary when it is written automatically (never for a
    /// confidential meeting without the local AI). `by_user`: see [`Session::stop_by_user`].
    fn after_end(&self, m: &Meeting, by_user: bool) -> Result<()> {
        // The one meeting that may be resumed, until another starts.
        self.inner.db.set_runtime(crate::core::RESUMABLE, &m.id)?;
        let fresh = self.inner.db.get_meeting(&m.id)?.unwrap_or_else(|| m.clone());
        // Its audio is kept now, when keeping is on for it (D-004), a crash recovery included.
        if !fresh.confidential && self.inner.db.meeting_audio(&m.id)?.is_some() {
            crate::meeting_audio::keep_in_background(&self.inner, &m.id);
        }
        let report = self.inner.settings().report.clone();
        // No context window for a confidential meeting (D-001).
        let prompt = by_user && report.ask_context_on_stop && !fresh.confidential;
        // Confidential: processed only when the local AI writes its summary (D-001).
        if fresh.confidential && !self.inner.confidential_local_summary() {
            self.inner.db.set_meeting_status(&m.id, "done")?;
            // Nothing else to process: with a 0-day retention, its recording goes now.
            self.release_audio(&m.id);
        } else {
            // Writing at once would leave no time to use the window: held until the user is done.
            if prompt && report.auto_summary && report.context_delay_s == 0 {
                let until = crate::db::utc_in(crate::report::STOP_WINDOW_HOLD_S);
                self.inner.summary_holds.lock().unwrap_or_else(|e| e.into_inner()).insert(m.id.clone(), until);
            }
            let dir = crate::paths::meeting_subdir(&crate::paths::cache_dir(), &m.id);
            let readable = |file: &str| dir.as_deref().is_some_and(|d| recording::has_readable_wav(&d.join(file)));
            let other = if fresh.in_person() { "them.wav" } else { "me.wav" };
            // The diarize job first retranscribes both channels with the final model.
            let retranscribed = self.inner.settings().final_language().is_some();
            // A diarization still to come queues the summary once it is over.
            let diarizing = self.inner.db.has_job(JobKind::Diarize, &m.id, &["pending", "running"])?;
            if !diarizing && self.sidecar.is_some() && (readable(diarize_file(&fresh)) || (retranscribed && readable(other))) {
                self.inner.db.enqueue_job(JobKind::Diarize, Some(&m.id), &serde_json::json!({}))?;
            } else if !diarizing && report.auto_summary {
                let start = crate::report::scheduled_start(&self.inner, &fresh)?;
                self.inner.db.enqueue_report_once(&m.id, start.as_deref())?;
            } else if !diarizing {
                self.inner.db.settle_without_summary(&m.id)?;
                self.release_audio(&m.id);
            }
            self.inner.jobs_notify.notify_one();
            self.inner.emit(CoreEvent::Notify {
                title: self.inner.tr("Réunion terminée", "Meeting ended"),
                body: self.ended_body(&fresh, &report),
                route: Some(format!("/meetings/{}", m.id)),
            });
        }
        self.inner.emit(CoreEvent::MeetingsChanged);
        if prompt {
            *self.inner.stop_prompt.lock().unwrap_or_else(|e| e.into_inner()) = Some(m.id.clone());
            self.inner.emit(CoreEvent::StopPrompt);
        }
        Ok(())
    }

    fn release_audio(&self, meeting_id: &str) {
        if let Err(e) = crate::maintenance::release_audio_if_done(&self.inner, meeting_id) {
            tracing::warn!("cannot tell whether the audio of meeting {meeting_id} may be deleted: {e:#}");
        }
    }

    /// Body of the "Meeting ended" notification: it promises a summary only when one is written
    /// automatically.
    fn ended_body(&self, m: &Meeting, report: &crate::settings::ReportSettings) -> String {
        let en = self.inner.lang() == "en";
        if !report.auto_summary {
            return match (m.confidential, en) {
                (true, false) => "Cliquez pour rédiger le compte rendu avec l'IA locale.".into(),
                (true, true) => "Click to write the summary with the local AI.".into(),
                (false, false) => "Cliquez pour rédiger le compte rendu ou ajouter du contexte.".into(),
                (false, true) => "Click to write the summary or add context.".into(),
            };
        }
        let delay = report.context_delay_s;
        // The delay counts from the end: a meeting left live by a crash may have ended long ago.
        let waits = delay > 0
            && m.ended_at.as_deref().and_then(steno_protocol::parse_rfc3339).is_some_and(|end| {
                end.timestamp().checked_add(jiff::SignedDuration::from_secs(i64::from(delay))).is_ok_and(|t| t > jiff::Timestamp::now())
            });
        match (waits, en) {
            // A confidential meeting: no context to add, its summary is the local AI's.
            _ if m.confidential && !en => "Compte rendu par l'IA locale en préparation…".into(),
            _ if m.confidential => "Local AI summary in preparation…".into(),
            (true, false) => {
                format!("Compte rendu dans {} : cliquez pour ajouter du contexte ou des documents.", crate::text::human_delay(delay))
            }
            (true, true) => format!("Summary in {}: click to add context or documents.", crate::text::human_delay(delay)),
            (false, false) => "Compte rendu en préparation…".into(),
            (false, true) => "Preparing the summary…".into(),
        }
    }
}

/// Why a capture starts.
enum Begin {
    /// A new or a planned meeting.
    New { call_title: Option<String> },
    /// A stopped meeting listened to again: where its timeline and speaker labels stand, and what
    /// to put back if the capture cannot start.
    Resume { t_max: f64, speaker_offset: u32, ended_at: Option<String>, status: String },
}

/// End time of a meeting left live by a crash, a logout or a quit that could not wait: its last
/// sentence, never the next start (which may be the next morning). That is the later of the time
/// the sidecar stamped on the last sentence and the latest sentence end on the recording's
/// timeline counted from the start, written in the start's offset; a time before the start or
/// after now does not count. The start when nothing was transcribed; a start that is not a time is
/// kept as it is (now if empty).
pub(super) fn stale_meeting_end(started_at: &str, last_segment_ts: Option<&str>, max_segment_end_s: Option<f64>) -> String {
    let Some(start) = steno_protocol::parse_rfc3339(started_at) else {
        return if started_at.is_empty() { now_iso() } else { started_at.to_string() };
    };
    let stamped = last_segment_ts.and_then(steno_protocol::parse_rfc3339).map(|t| t.timestamp());
    let on_timeline = max_segment_end_s
        .filter(|s| *s > 0.0)
        .and_then(|s| jiff::SignedDuration::try_from_secs_f64(s.ceil()).ok())
        .and_then(|d| start.timestamp().checked_add(d).ok());
    let range = start.timestamp()..=jiff::Timestamp::now();
    [stamped, on_timeline]
        .into_iter()
        .flatten()
        .filter(|t| range.contains(t))
        .max()
        .map_or_else(|| started_at.to_string(), |end| steno_protocol::iso8601(&end.to_zoned_datetime(start.time_zone().clone())))
}

/// Title of a meeting started without one and without a call window title, in the interface
/// language: « Réunion du 30/11 à 14:05 », "Meeting on Nov 30 at 14:05".
pub(super) fn inferred_title(now: &jiff::ZonedDateTime, lang: &str) -> String {
    crate::i18n::tr(
        lang,
        &format!("Réunion du {}", now.strftime("%d/%m à %H:%M")),
        &format!("Meeting on {}", now.strftime("%b %-d at %H:%M")),
    )
}

/// A title the user typed names this planned meeting: the same title once dates, numbers and the
/// call app's suffix are left out (`text::title_key`).
fn same_meeting_title(typed: &str, planned: Option<&str>) -> bool {
    let key = crate::text::title_key(typed);
    !key.is_empty() && planned.is_some_and(|p| crate::text::title_key(p) == key)
}
