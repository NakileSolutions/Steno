//! Sidecar events: calls, segments, the wake word, asides and the periodic tick.

use super::*;
use crate::i18n::tr;

impl Session {
    pub(super) async fn on_event(&mut self, ev: SidecarEvent) {
        match ev {
            SidecarEvent::Ready { version, asr } => {
                tracing::info!("sidecar prêt (v{version}, {asr})");
                self.backoff = Duration::from_secs(2);
                self.send_watch();
            }
            SidecarEvent::Permissions { microphone, system_audio, accessibility, calendar } => {
                let _ = self.inner.db.set_runtime(
                    "permissions",
                    &serde_json::json!({"microphone": microphone, "system_audio": system_audio, "accessibility": accessibility, "calendar": calendar}).to_string(),
                );
            }
            SidecarEvent::Calendar { events } => self.on_calendar_answer(events),
            SidecarEvent::Call { active, app, title } => self.on_call(&app, active, title).await,
            SidecarEvent::TeamsCall { active, title } => self.on_call("teams", active, title).await,
            SidecarEvent::Segment { ts, t0, t1, channel, text, private, speaker } => {
                let segment = IncomingSegment { ts, t0, t1, channel: &channel, text: &text, private, live_speaker: speaker.as_deref() };
                if let Err(e) = self.on_segment(segment) {
                    tracing::error!("segment non enregistré : {e:#}");
                }
                // A sentence means the live model is ready: its download notice is over.
                if let Some(notice) = self.model_notice.take() {
                    self.inner.set_live_state(|s| {
                        if s.last_error.as_ref() == Some(&notice) {
                            s.last_error = None;
                        }
                    });
                }
            }
            SidecarEvent::Devices { inputs, outputs } => {
                *self.inner.audio_devices.lock().unwrap_or_else(|e| e.into_inner()) = crate::sidecar::AudioDevices { inputs, outputs };
            }
            SidecarEvent::Level { me, them } => {
                self.levels = Levels { me, them };
                if self.last_level_emit.elapsed() >= Duration::from_millis(250) {
                    self.last_level_emit = Instant::now();
                    let l = self.levels.clone();
                    self.inner.set_live_state(|s| s.levels = l);
                }
            }
            SidecarEvent::State { state } => {
                if self.capturing && matches!(state.as_str(), "listening" | "recording") {
                    self.accepting_segments = true;
                }
                // Not while a stopped meeting drains: its state stays `processing`.
                if self.meeting.is_some() && !self.ending {
                    let st = if self.paused {
                        "paused".to_string()
                    } else if state == "stopped" {
                        "listening".to_string()
                    } else {
                        state
                    };
                    self.inner.set_live_state(|s| s.state = st);
                }
            }
            SidecarEvent::WakeTest { text } => {
                if !self.wake_waiters.is_empty() {
                    let w = self.wake_waiters.remove(0);
                    let _ = w.send(Ok(text));
                }
            }
            SidecarEvent::Diarization { meeting_id, turns } => {
                let key = if self.diarize_waiters.contains_key(&meeting_id) {
                    Some(meeting_id)
                } else {
                    self.diarize_waiters.keys().next().cloned()
                };
                if let Some(k) = key
                    && let Some(w) = self.diarize_waiters.remove(&k)
                {
                    let _ = w.send(Ok(turns));
                }
            }
            SidecarEvent::Retranscription { meeting_id, items } => {
                let key = if self.retranscribe_waiters.contains_key(&meeting_id) {
                    Some(meeting_id)
                } else {
                    self.retranscribe_waiters.keys().next().cloned()
                };
                if let Some(w) = key.and_then(|k| self.retranscribe_waiters.remove(&k)) {
                    let _ = w.send(Ok(items));
                }
            }
            SidecarEvent::Error { code, message, recoverable } => {
                tracing::warn!("sidecar : {code} {message}");
                let msg = format!("{code} : {message}");
                // Older sidecars sent these failures under a generic code with a French
                // message: the text match stays for one release as a fallback for them.
                let legacy = matches!(code.as_str(), "asr_failed" | "model_missing" | "bad_command" | "mic_denied" | "device_changed");
                let lower = message.to_lowercase();
                if code == "retranscribe_failed" || (legacy && lower.contains("retranscription")) {
                    for (_, w) in self.retranscribe_waiters.drain() {
                        let _ = w.send(Err(anyhow!(msg.clone())));
                    }
                    // Sans gravité : le compte rendu suit avec la transcription du direct.
                    return;
                }
                if code == "diarize_failed" || (legacy && lower.contains("diarisation")) {
                    for (_, w) in self.diarize_waiters.drain() {
                        let _ = w.send(Err(anyhow!(msg.clone())));
                    }
                    // Sans gravité : le compte rendu suit avec « Eux ». Rien à afficher.
                    return;
                }
                if code == "wake_test_failed" || (legacy && lower.contains("test")) {
                    for w in self.wake_waiters.drain(..) {
                        let _ = w.send(Err(anyhow!(msg.clone())));
                    }
                    // The test shows its own failure; the capture is fine (the next test or
                    // `start` retries the model), so it is never marked as failed (issue #315).
                    if code == "wake_test_failed" {
                        return;
                    }
                }
                if code == "model_missing" && recoverable {
                    // The live model is being downloaded (Linux, first use): a notice, not an
                    // error, shown without its code until the first sentence (issue #327).
                    self.inner.set_live_state(|s| s.last_error = Some(message.clone()));
                    self.inner.emit(CoreEvent::Notify {
                        title: self.inner.tr("⏳ Préparation de la transcription", "⏳ Preparing transcription"),
                        body: crate::i18n_messages::localize(self.inner.lang(), &message),
                        route: Some("/live".into()),
                    });
                    self.model_notice = Some(message);
                    return;
                }
                self.inner.set_live_state(|s| {
                    s.last_error = Some(msg.clone());
                    if !recoverable {
                        s.sidecar = "error".into();
                    }
                });
                if code == "device_missing" {
                    self.inner.emit(CoreEvent::Notify {
                        title: self.inner.tr("🎙 Micro introuvable", "🎙 Microphone not found"),
                        body: crate::i18n_messages::localize(self.inner.lang(), &message),
                        route: Some("/settings/audio".into()),
                    });
                }
                if code == "recording_failed" {
                    // Sent once per capture: without the audio files, the end-of-meeting speaker
                    // identification and retranscription only cover what was recorded.
                    self.inner.emit(CoreEvent::Notify {
                        title: self.inner.tr("🎙 Audio de la réunion non enregistré", "🎙 Meeting audio not recorded"),
                        body: crate::i18n_messages::localize(self.inner.lang(), &message),
                        route: Some("/live".into()),
                    });
                }
                if !recoverable && matches!(code.as_str(), "mic_denied" | "system_audio_denied") {
                    self.inner.emit(CoreEvent::Notify {
                        title: self.inner.tr("⚠️ Permission manquante", "⚠️ Missing permission"),
                        body: crate::i18n_messages::localize(self.inner.lang(), &message),
                        route: Some("/settings/audio".into()),
                    });
                }
            }
            // A recording import runs in a sidecar of its own (`recording_import`): never this one.
            SidecarEvent::FileProgress { .. }
            | SidecarEvent::FileSegment { .. }
            | SidecarEvent::FileDone { .. }
            | SidecarEvent::Unknown => {}
        }
    }

    /// The sidecar process ended (its event stream closed): pending requests fail and a
    /// restart is scheduled with a growing backoff.
    pub(super) fn on_sidecar_exit(&mut self) {
        self.accepting_segments = false;
        self.sidecar = None;
        self.events = None;
        // Not while a stopped meeting drains: nothing is left to capture.
        if self.capturing && !self.ending {
            let title = self.inner.tr("⚠️ Capture audio interrompue", "⚠️ Audio capture interrupted");
            let body = self.inner.tr(
                "La capture audio s'est arrêtée : rien n'est transcrit pour le moment. La réunion continue et Sténo relance la capture.",
                "Audio capture stopped: nothing is being transcribed for now. The meeting goes on and Sténo is restarting the capture.",
            );
            self.report_capture_failure(title, body);
        }
        for w in self.wake_waiters.drain(..) {
            let _ = w.send(Err(anyhow!("le sidecar audio s'est arrêté")));
        }
        for (_, w) in self.diarize_waiters.drain() {
            let _ = w.send(Err(anyhow!("le sidecar audio s'est arrêté")));
        }
        for (_, w) in self.retranscribe_waiters.drain() {
            let _ = w.send(Err(anyhow!("le sidecar audio s'est arrêté")));
        }
        self.fail_calendar_requests("le sidecar audio s'est arrêté");
        self.inner.set_live_state(|s| s.sidecar = "error".into());
        self.restart_at = Some(Instant::now() + self.backoff);
        self.backoff = (self.backoff * 2).min(Duration::from_secs(60));
    }

    /// Tells the user, once, that the meeting is not being transcribed in full. Listening goes on.
    fn report_capture_failure(&mut self, title: String, body: String) {
        if self.capture_failure.is_some() {
            return;
        }
        self.capture_failure = Some(body.clone());
        self.inner.set_live_state(|s| s.last_error = Some(body.clone()));
        self.inner.emit(CoreEvent::Notify { title, body, route: Some("/live".into()) });
    }

    /// The reported failure is over: a sentence was saved, or the meeting ended.
    pub(super) fn clear_capture_failure(&mut self) {
        if let Some(failure) = self.capture_failure.take() {
            self.inner.set_live_state(|s| {
                if s.last_error.as_ref() == Some(&failure) {
                    s.last_error = None;
                }
            });
        }
    }

    /// Appel détecté ou terminé dans une app de visio. **Jamais** de démarrage ni d'arrêt
    /// automatique de l'écoute : au plus une notification qui propose de démarrer.
    async fn on_call(&mut self, app: &str, active: bool, title: Option<String>) {
        let s = self.inner.settings();
        let Some(conf) = s.audio.call_app(app).filter(|a| a.enabled).cloned() else {
            tracing::debug!("appel ignoré : app « {app} » non surveillée");
            return;
        };
        let title = title.filter(|t| !t.trim().is_empty());
        let was_active = self.calls.iter().any(|(a, _)| a == app);
        if active {
            match self.calls.iter_mut().find(|(a, _)| a == app) {
                Some(c) => {
                    if title.is_some() {
                        c.1 = title.clone();
                    }
                }
                None => self.calls.push((app.to_string(), title.clone())),
            }
        } else {
            self.calls.retain(|(a, _)| a != app);
        }
        self.publish_call_state();
        match &self.meeting {
            Some(m) if active && m.call_app.as_deref() == Some(app) => {
                // Le titre de la fenêtre d'appel remplace un titre déduit (jamais celui saisi).
                if let Some(t) = &title
                    && m.title_source.as_deref() != Some("user")
                {
                    let id = m.id.clone();
                    let _ = self.inner.db.set_meeting_title_auto(&id, t, "call_window");
                    if let Some(mm) = &mut self.meeting {
                        mm.title = Some(t.clone());
                        mm.title_source = Some("call_window".into());
                    }
                    self.inner.emit(CoreEvent::MeetingsChanged);
                    // An excluded meeting (Settings → Privacy) is confidential, whenever its title comes.
                    if let Err(e) = self.inner.confidential_if_excluded(&id, t) {
                        tracing::warn!("meeting {id}: excluded title, but not made confidential: {e:#}");
                    }
                }
            }
            None if active && !was_active && s.audio.auto_detect_calls && !self.title_excluded(title.as_deref()) => {
                // The shortcut is only named where the app registered it (never under Wayland).
                let registered = crate::permissions::app_shortcuts(&self.inner.db).is_some_and(|a| a.global);
                let who = crate::settings::short_app_name(&conf);
                let lang = s.lang();
                let call_title = title.as_deref().map(|t| tr(lang, &format!("« {t} ». "), &format!("“{t}”. "))).unwrap_or_default();
                let start = start_listening_hint(lang, cfg!(target_os = "macos"), registered.then_some(s.audio.shortcuts.toggle.as_str()));
                self.inner.emit(CoreEvent::Notify {
                    title: if conf.browser {
                        tr(lang, "Appel détecté dans le navigateur", "Call detected in the browser")
                    } else {
                        tr(lang, &format!("Appel {who} détecté"), &format!("{who} call detected"))
                    },
                    body: format!("{call_title}{start}"),
                    route: Some("/live".into()),
                });
            }
            _ => {}
        }
    }

    /// Writes a sentence of the meeting, with its speaker.
    pub(super) fn save_segment(&self, m: &Meeting, mut segment: NewSegment, live_speaker: Option<&str>) -> Result<Segment> {
        // Canal « them » : intervenant reconnu en direct (« S3 » → « Eux-3 »), sinon « Eux ».
        segment.speaker = if segment.channel == "me" && m.in_person() {
            // Présentiel : toutes les voix passent par le micro ; intervenants identifiés en fin de réunion.
            "Salle".to_string()
        } else if segment.channel == "me" {
            "Moi".to_string()
        } else {
            match live_speaker.and_then(crate::sidecar::live_speaker_label).map(|l| shifted(l, self.speaker_offset)) {
                Some(label) => {
                    self.inner.db.upsert_speaker(&m.id, &label, None)?;
                    label
                }
                None => "Eux".to_string(),
            }
        };
        self.inner.db.insert_segment(&segment)
    }

    fn on_segment(&mut self, segment: IncomingSegment<'_>) -> Result<()> {
        if !self.accepting_segments {
            return Ok(());
        }
        let IncomingSegment { ts, t0, t1, channel, text, private, live_speaker } = segment;
        let Some(m) = self.meeting.clone() else { return Ok(()) };
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        let t0 = t0.map(|t| t + self.t_offset);
        let t1 = t1.map(|t| t + self.t_offset);
        let (a, b) = (t0.unwrap_or(self.t_max), t1.or(t0).unwrap_or(self.t_max));
        self.t_max = self.t_max.max(b);
        let me = channel == "me";
        let private = me && (private || self.aside);
        let saved = self.save_segment(
            &m,
            NewSegment {
                meeting_id: m.id.clone(),
                ts,
                t0,
                t1,
                channel: if me { "me".into() } else { "them".into() },
                speaker: String::new(),
                text: text.to_string(),
                private,
                is_echo: false,
            },
            live_speaker,
        );
        let seg = match saved {
            Ok(seg) => seg,
            Err(e) => {
                let title = self.inner.tr("⚠️ Phrase non enregistrée", "⚠️ Sentence not saved");
                let body = self.inner.tr(
                    "Une phrase de la réunion n'a pas pu être enregistrée (disque plein ?). La réunion continue.",
                    "A sentence of the meeting could not be saved (disk full?). The meeting goes on.",
                );
                self.report_capture_failure(title, body);
                return Err(e);
            }
        };
        self.clear_capture_failure();
        let mut seg = seg;
        if me {
            // Private sentences too: the loudspeaker echo of the call heard while the aside key is
            // held is not part of the request (issue #228). The mark keeps the sentence private.
            if self.echo.check_me(seg.id, a, b, text) {
                self.inner.db.mark_echo(seg.id)?;
                seg.is_echo = true;
                self.echo_ids.insert(seg.id);
            }
        } else {
            for id in self.echo.add_them(a, b, text) {
                self.inner.db.mark_echo(id)?;
                self.echo_ids.insert(id);
                if let Some(updated) = self.inner.db.get_segment(id)? {
                    self.inner.emit(CoreEvent::Segment(updated));
                }
            }
            if let Some(cmd) = self.assembler.observe_them(&self.detector, a) {
                self.handle_assembled(cmd);
            }
        }
        self.inner.emit(CoreEvent::Segment(seg.clone()));
        if me && !seg.is_echo {
            if private {
                // Seuls les apartés déclenchés par le raccourci forment une demande.
                if self.aside || self.aside_flush_at.is_some() {
                    self.aside_buf.push((seg.id, seg.text.clone()));
                    // Key released: give the call channel's copy of an echo time to arrive.
                    if let Some(at) = self.aside_flush_at {
                        self.aside_flush_at = Some(at.max(Instant::now() + ASIDE_ECHO_GUARD));
                    }
                }
            } else {
                let u = Utterance { id: seg.id, t0: a, t1: b, text: seg.text.clone() };
                for cmd in self.assembler.push_me(&self.detector, &u, Instant::now()) {
                    self.handle_assembled(cmd);
                }
            }
        }
        Ok(())
    }

    pub(super) fn handle_assembled(&mut self, a: Assembled) {
        if a.segment_ids.iter().any(|id| self.echo_ids.contains(id)) {
            return;
        }
        let Some(d) = a.detection else { return };
        let Some(m) = &self.meeting else { return };
        self.signal_command();
        if let Err(e) = create_request(&self.inner, Some(&m.id), "voice", d.intent, &d.query, d.verb.as_deref(), &a.segment_ids) {
            tracing::warn!("commande vocale non créée : {e:#}");
        }
    }

    pub(super) fn flush_aside(&mut self) {
        self.aside_flush_at = None;
        // Sentences found to be an echo of the call after they were buffered are left out.
        let echo_ids = &self.echo_ids;
        self.aside_buf.retain(|(id, _)| !echo_ids.contains(id));
        if self.aside_buf.is_empty() {
            return;
        }
        let ids: Vec<i64> = self.aside_buf.iter().map(|(i, _)| *i).collect();
        let text = self.aside_buf.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" ");
        self.aside_buf.clear();
        let Some(m) = &self.meeting else { return };
        if let Some(d) = self.detector.detect_aside(&text) {
            self.signal_command();
            if let Err(e) = create_request(&self.inner, Some(&m.id), "hotkey", d.intent, &d.query, d.verb.as_deref(), &ids) {
                tracing::warn!("demande en aparté non créée : {e:#}");
            }
        }
    }

    pub(super) async fn on_tick(&mut self) {
        self.close_stale_if_idle().await;
        let now = Instant::now();
        if let Some(a) = self.assembler.tick(&self.detector, now) {
            self.handle_assembled(a);
        }
        if self.aside_flush_at.map(|t| now >= t).unwrap_or(false) && !self.aside {
            self.flush_aside();
        }
        if self.end_at.map(|t| now >= t).unwrap_or(false)
            && let Err(e) = self.stop_by_user().await
        {
            tracing::error!("fin de réunion : {e:#}");
        }
        self.expire_calendar_request(now);
        if self.restart_at.map(|t| now >= t).unwrap_or(false) && self.sidecar.is_none() {
            self.restart_at = None;
            self.start_sidecar().await;
        }
    }
}

/// `Eux-2` shifted by 3 is `Eux-5`.
fn shifted(label: String, offset: u32) -> String {
    match label.strip_prefix("Eux-").and_then(|n| n.parse::<u32>().ok()) {
        Some(n) if offset > 0 => format!("Eux-{}", n.saturating_add(offset)),
        _ => label,
    }
}

/// End of the "call detected" notification: where to start listening. The icon is in the menu
/// bar on macOS, in the system tray on Linux; the toggle shortcut is named only when given (it
/// works) and set.
pub(super) fn start_listening_hint(lang: &str, macos: bool, shortcut: Option<&str>) -> String {
    let shortcut = shortcut.map(str::trim).filter(|s| !s.is_empty());
    match (macos, shortcut) {
        (true, Some(k)) => tr(
            lang,
            &format!("Démarrer l'écoute : icône Sténo dans la barre de menus ou {k}."),
            &format!("Start listening: Sténo icon in the menu bar or {k}."),
        ),
        (true, None) => tr(lang, "Démarrer l'écoute : icône Sténo dans la barre de menus.", "Start listening: Sténo icon in the menu bar."),
        (false, Some(k)) => tr(
            lang,
            &format!("Démarrer l'écoute : icône Sténo dans la zone de notification ou {k}."),
            &format!("Start listening: Sténo icon in the system tray or {k}."),
        ),
        (false, None) => {
            tr(lang, "Démarrer l'écoute : icône Sténo dans la zone de notification.", "Start listening: Sténo icon in the system tray.")
        }
    }
}
