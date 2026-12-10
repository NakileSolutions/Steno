//! Updates, permissions, onboarding and wake word checks.

use super::Core;
use crate::live::LiveCmd;
use anyhow::{Result, bail};

impl Core {
    // ------------------------------------------------------------------ mises à jour

    pub fn update_status(&self) -> crate::updates::UpdateStatus {
        self.inner.update_status()
    }

    pub async fn check_update(&self) -> Result<crate::updates::UpdateStatus> {
        crate::updates::check(&self.inner).await
    }

    /// Installs the latest release and waits until it is done (a few minutes), for
    /// `steno update --install`. `prebuilt`: the user confirmed replacing a build from source
    /// with the verified prebuilt release.
    ///
    /// # Errors
    ///
    /// Fails when the release cannot be found, verified or installed.
    pub async fn install_update_now(&self, prebuilt: bool) -> Result<()> {
        crate::updates::install(self.inner.clone(), prebuilt).await
    }

    /// Lance l'installation en arrière-plan (quelques minutes) ; l'avancement arrive par
    /// `steno://update`. `prebuilt`: the user confirmed replacing a build from source with the
    /// verified prebuilt release (`UpdateStatus.prebuilt_fallback`).
    pub fn install_update(&self, prebuilt: bool) -> Result<()> {
        let st = self.inner.update_status();
        if !st.available {
            bail!("aucune nouvelle version à installer");
        }
        if self.inner.db.live_meeting()?.is_some() {
            bail!("une réunion est en cours : installez la mise à jour après la réunion");
        }
        // Appelée hors du moteur asynchrone (commande synchrone), `tokio::spawn` paniquerait et
        // arrêterait l'app : on refuse proprement.
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            bail!("installation impossible hors du moteur asynchrone de l'app");
        };
        let inner = self.inner.clone();
        let tasks = inner.tasks.clone();
        tasks.spawn_on(
            async move {
                if let Err(e) = crate::updates::install(inner, prebuilt).await {
                    tracing::warn!("mise à jour : {e:#}");
                }
            },
            &rt,
        );
        Ok(())
    }

    /// Windows: starts the update installer verified and staged by [`Self::install_update`], if
    /// any, silently and detached; `relaunch` makes it start the new version once done. Call it
    /// once the core has wound down, just before the app exits ("Quit", "Restart"): the installer
    /// replaces the app's files. Returns whether an installer was started; elsewhere, or when
    /// nothing is staged, `false`. A staged installer whose file changed since it was verified is
    /// not started.
    pub fn launch_staged_update(&self, relaunch: bool) -> bool {
        match crate::updates::launch_staged(relaunch) {
            Ok(started) => started,
            Err(e) => {
                tracing::warn!("update installer not started: {e:#}");
                false
            }
        }
    }

    // ------------------------------------------------------------------ direct

    // ------------------------------------------------------------------ permissions

    /// Dernier état connu des permissions, complété des informations système (serveur son,
    /// session graphique, raccourcis globaux). Redemande l'état au sidecar : la lecture suivante
    /// reflète un changement fait entre-temps dans les réglages du système.
    pub fn permissions(&self) -> crate::permissions::Permissions {
        self.inner.send_live(LiveCmd::RefreshPermissions);
        let mut p = self
            .inner
            .db
            .get_runtime("permissions")
            .ok()
            .flatten()
            .and_then(|(s, _)| serde_json::from_str::<crate::permissions::Permissions>(&s).ok())
            .unwrap_or_default();
        p.available = self.inner.live_state.lock().unwrap_or_else(|e| e.into_inner()).sidecar == "running";
        crate::permissions::with_system_info(p, &self.inner.db)
    }

    /// Affiche l'invite macOS du droit (sans effet s'il a déjà été accordé ou refusé). Sous
    /// Linux, le sidecar revérifie seulement l'accès (il n'y a pas d'invite).
    pub fn request_permission(&self, kind: &str) -> Result<()> {
        crate::permissions::check_kind(kind)?;
        if !self.inner.send_live(LiveCmd::RequestPermission(kind.to_string())) {
            if cfg!(target_os = "macos") {
                anyhow::bail!("la capture audio n'est pas démarrée : ouvrez les Réglages Système");
            }
            anyhow::bail!("la capture audio n'est pas démarrée");
        }
        Ok(())
    }

    pub fn open_permission_settings(&self, kind: &str) -> Result<()> {
        crate::permissions::open_settings(kind)
    }

    /// L'assistant de premier lancement est terminé (ou passé) : il ne s'ouvrira plus.
    pub fn complete_onboarding(&self) -> Result<()> {
        self.inner.db.set_runtime("onboarded", "1")
    }

    pub fn onboarded(&self) -> Result<bool> {
        Ok(self.inner.db.get_runtime("onboarded")?.is_some())
    }

    // ------------------------------------------------------------------ mot d'appel

    pub fn check_wake_word(&self, word: &str, strict: bool) -> Result<crate::wake::check::WakeCheck> {
        crate::wake::check::check_wake_word(word, strict, Some(&self.inner.db), self.inner.lang())
    }

    pub fn generate_variants(&self, word: &str) -> crate::wake::variants::VariantCheck {
        let settings = self.settings();
        crate::wake::variants::check(word, &crate::wake::variants::generate(word), &settings.audio.vocabulary, settings.lang())
    }

    pub fn check_variants(&self, word: &str, variants: &[String]) -> crate::wake::variants::VariantCheck {
        let settings = self.settings();
        crate::wake::variants::check(word, variants, &settings.audio.vocabulary, settings.lang())
    }

    pub fn wake_detect(&self, text: &str) -> Option<crate::wake::Detection> {
        crate::wake::Detector::new(&self.settings().voice).detect(text)
    }
}
