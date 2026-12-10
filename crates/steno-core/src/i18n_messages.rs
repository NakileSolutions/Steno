//! Traduction anglaise des messages d'erreur et de diagnostic rédigés en français par le cœur
//! (erreurs `anyhow`, `steno doctor`, erreurs du sidecar audio).
//!
//! Les messages restent écrits en français dans le code ; la traduction se fait aux frontières
//! (commandes de l'app, API HTTP, diagnostic, état du direct, notifications d'échec) avec
//! [`localize`]. Dans les motifs, `{}` remplace toute partie variable ; le modèle anglais
//! reprend les `{}` dans le même ordre.

use regex::Regex;
use std::sync::OnceLock;

/// (motif français, modèle anglais).
static TABLE: &[(&str, &str)] = &[
    // ------------------------------------------------------------ core/
    ("agent inconnu", "unknown agent"),
    ("création des dossiers de données", "creating the data folders"),
    ("ouverture de la base de données", "opening the database"),
    ("chargement des réglages", "loading the settings"),
    ("lecture de l'état de l'assistant de démarrage", "reading the onboarding state"),
    ("création de l'icône de la barre des menus", "creating the menu bar icon"),
    (
        "la base de données {} a été écrite par une version plus récente de Sténo (schéma {}, cette version connaît jusqu'au {}) : vos données sont intactes ; réinstallez la version plus récente pour les retrouver",
        "the database {} was written by a newer version of Sténo (schema version {}, this version knows up to {}): your data is unchanged; install the newer version again to use it",
    ),
    ("agent inconnu : {}", "unknown agent: {}"),
    ("aucun nom de fichier libre pour l'export automatique de la réunion {}", "no free file name for the automatic export of meeting {}"),
    ("réunion confidentielle : aucun appel IA", "confidential meeting: no AI calls"),
    ("la session de l'agent a expiré ; relancez la demande", "the agent session has expired; send the request again"),
    ("aucune nouvelle version à installer", "no new version to install"),
    (
        "une réunion est en cours : installez la mise à jour après la réunion",
        "a meeting is in progress: install the update after the meeting",
    ),
    ("installation impossible hors du moteur asynchrone de l'app", "cannot install outside the app's async runtime"),
    ("la capture audio n'est pas démarrée : ouvrez les Réglages Système", "audio capture is not started: open System Settings"),
    ("la session en direct n'est pas démarrée", "the live session is not started"),
    ("la capture audio n'est pas démarrée", "audio capture is not started"),
    ("session en direct arrêtée", "live session stopped"),
    ("réunion introuvable", "meeting not found"),
    ("le titre est vide", "the title is empty"),
    ("la note est vide", "the note is empty"),
    // Extracts (issue #947).
    ("choisissez au moins une phrase pour l'extrait", "choose at least one sentence for the extract"),
    ("un extrait a au plus {} phrases", "an extract has at most {} sentences"),
    ("réunion confidentielle : pas d'extrait", "confidential meeting: no extracts"),
    ("phrase introuvable dans cette réunion", "sentence not found in this meeting"),
    ("une phrase dite en aparté ne va jamais dans un extrait", "a sentence said during an aside never goes in an extract"),
    ("un écho ne va pas dans un extrait", "an echo does not go in an extract"),
    ("moment marqué introuvable", "marked moment not found"),
    ("seul un moment marqué hors aparté peut devenir un extrait", "only a marked moment outside an aside can become an extract"),
    ("ce moment marqué n'a pas d'heure dans la transcription", "this marked moment has no time in the transcript"),
    ("aucune phrase transcrite autour de ce moment", "no sentence was transcribed around this moment"),
    ("extrait introuvable", "extract not found"),
    ("ce passage n'est plus dans la transcription", "this passage is no longer in the transcript"),
    ("titre de l'extrait trop long (plus de {} caractères)", "extract title too long (over {} characters)"),
    ("connecteur introuvable", "connector not found"),
    ("dépôt introuvable", "repository not found"),
    ("ce dossier est déjà dans la liste des dépôts", "this folder is already in the repository list"),
    ("cette réunion n'est pas une réunion prévue", "this meeting is not a planned meeting"),
    ("une autre réunion a été démarrée ({})", "another meeting was started ({})"),
    ("aucune écoute en cours", "not listening"),
    ("une écoute est déjà en cours", "already listening"),
    ("cette réunion ne peut plus être reprise", "this meeting can no longer be resumed"),
    ("la capture audio n'est pas disponible", "audio capture is not available"),
    ("la demande est vide", "the request is empty"),
    ("phrase introuvable", "sentence not found"),
    ("la réunion est encore en cours", "the meeting is still in progress"),
    ("arrêtez l'écoute avant de supprimer cette réunion", "stop listening before deleting this meeting"),
    ("arrêtez l'écoute avant de tout supprimer", "stop listening before deleting everything"),
    ("modèle de compte rendu inconnu : {}", "unknown summary template: {}"),
    ("exemple trop court : collez un compte rendu complet", "example too short: paste a complete summary"),
    ("l'agent n'a pas proposé de format", "the agent did not suggest a format"),
    (
        "CLI « steno » introuvable : réinstallez Sténo (script d'installation, ou « make install » s'il est compilé depuis les sources)",
        "“steno” CLI not found: reinstall Sténo (install script, or “make install” if it is built from source)",
    ),
    ("aucun agent compatible trouvé (Claude Code, Codex…)", "no compatible agent found (Claude Code, Codex…)"),
    ("nom de fichier manquant", "missing file name"),
    ("contenu du fichier illisible (base64 attendu)", "unreadable file content (base64 expected)"),
    ("document introuvable", "document not found"),
    ("Corrélation impossible : {}", "Cannot correlate: {}"),
    ("corrélation impossible : {}", "cannot correlate: {}"),
    ("aucun compte rendu à corréler", "no summary to correlate"),
    ("une corrélation est déjà en cours", "a correlation is already in progress"),
    ("un compte rendu est déjà en cours de rédaction", "a summary is already being written"),
    ("écriture de {}", "writing {}"),
    ("aucune réunion en cours pour cette note", "no meeting in progress for this note"),
    ("identifiant de réunion invalide", "invalid meeting identifier"),
    // Kept meeting audio (D-004).
    ("l'audio d'une réunion confidentielle n'est jamais conservé", "the audio of a confidential meeting is never kept"),
    ("l'enregistrement de cette réunion n'est plus disponible", "the recording of this meeting is no longer available"),
    ("l'enregistrement de la réunion n'est plus disponible", "the meeting's recording is no longer available"),
    (
        "aucun encodeur audio trouvé (installez gstreamer1.0-tools, ffmpeg ou opus-tools)",
        "no audio encoder found (install gstreamer1.0-tools, ffmpeg or opus-tools)",
    ),
    ("encodage de l'audio impossible : {}", "cannot encode the audio: {}"),
    ("création de l'audio mixé", "creating the mixed audio"),
    // Audio of an extract (#947).
    ("réunion confidentielle : pas d'audio d'extrait", "confidential meeting: no extract audio"),
    ("l'audio de cette réunion n'est pas conservé sur cet ordinateur", "this meeting's audio is not kept on this computer"),
    ("aucune phrase de cet extrait n'a d'audio sur cet ordinateur", "no sentence of this extract has audio on this computer"),
    ("l'audio de cet extrait est vide", "this extract's audio is empty"),
    (
        "aucun décodeur audio trouvé (installez ffmpeg, gstreamer1.0-tools ou opus-tools)",
        "no audio decoder found (install ffmpeg, gstreamer1.0-tools or opus-tools)",
    ),
    ("décodage de l'audio impossible : {}", "cannot decode the audio: {}"),
    ("découpe de l'audio impossible : {}", "cannot cut the audio: {}"),
    ("fichier audio décodé illisible", "unreadable decoded audio"),
    ("création de l'audio de l'extrait", "creating the extract's audio"),
    ("création du dossier de travail", "creating the work folder"),
    ("sortie du décodeur indisponible", "the decoder's output is not available"),
    ("projet introuvable", "project not found"),
    ("le nom du projet est vide", "the project name is empty"),
    ("modèle de projet trop volumineux (plus de {} Ko)", "project template too large (over {} KB)"),
    ("ce projet est archivé", "this project is archived"),
    // ------------------------------------------------------------ recording_import
    ("chemin de l'enregistrement invalide", "invalid recording path"),
    ("enregistrement introuvable", "recording not found"),
    ("ce n'est pas un fichier audio ou vidéo", "this is not an audio or video file"),
    ("format de fichier non pris en charge", "unsupported file format"),
    ("ce fichier est vide", "this file is empty"),
    ("enregistrement trop volumineux (plus de 20 Go)", "recording too large (over 20 GB)"),
    ("moteur audio introuvable : réinstallez Sténo", "audio engine not found: reinstall Sténo"),
    ("un enregistrement est déjà en cours d'import", "a recording is already being imported"),
    (
        "une réunion est en cours d'écoute : importez l'enregistrement une fois l'écoute arrêtée",
        "a meeting is being listened to: import the recording once listening has stopped",
    ),
    ("aucune parole reconnue dans cet enregistrement", "no speech was recognized in this recording"),
    ("dossier temporaire de l'import", "temporary folder of the import"),
    ("projet illisible", "unreadable project"),
    ("tâche illisible", "unreadable job"),
    ("réglages du projet {} illisibles", "unreadable settings of project {}"),
    ("la corrélation est désactivée", "correlation is disabled"),
    ("le titre contient un mot d'exclusion", "the title contains an exclusion word"),
    ("les réunions utilisées ont changé entre-temps", "the meetings used have changed in the meantime"),
    ("l'agent n'a pas renvoyé de vérification lisible", "the agent returned no readable check"),
    (
        "la proposition de contexte a changé : relisez-la avant de l'accepter",
        "the context proposal has changed: read it again before accepting it",
    ),
    (
        "un projet confidentiel ne peut pas être fusionné dans un projet qui ne l'est pas",
        "a confidential project cannot be merged into one that is not",
    ),
    ("le contexte fusionné dépasserait {} caractères", "the merged context would exceed {} characters"),
    ("les documents fusionnés dépasseraient {} caractères", "the merged documents would exceed {} characters"),
    ("suggestions de projets écartées illisibles", "unreadable dismissed project suggestions"),
    ("langue inconnue : {}", "unknown language: {}"),
    ("mode de corrélation inconnu : {}", "unknown correlation mode: {}"),
    ("durée de conservation invalide", "invalid retention period"),
    (
        "la conservation d'un projet ne peut pas dépasser celle des réglages ({} jours)",
        "a project cannot keep transcripts longer than the settings ({} days)",
    ),
    ("le projet de cette réunion est confidentiel", "this meeting's project is confidential"),
    ("une réunion du projet est en cours", "a meeting of the project is in progress"),
    ("Vérification des actions impossible : {}", "Cannot check the actions: {}"),
    ("projet confidentiel : aucun appel IA", "confidential project: no AI calls"),
    ("État du projet impossible : {}", "Cannot write the project status: {}"),
    ("aucun compte rendu dans ce projet", "no summary in this project"),
    ("l'agent n'a pas rédigé d'état du projet", "the agent did not write a project status"),
    ("l'état du projet est déjà en cours de mise à jour", "the project status is already being updated"),
    ("aucune proposition de contexte", "no context proposal"),
    ("décision introuvable", "decision not found"),
    ("cette réunion ne vient pas d'un événement récurrent du calendrier", "this meeting does not come from a recurring calendar event"),
    ("choisissez d'abord le projet de la réunion", "choose the meeting's project first"),
    ("série introuvable", "series not found"),
    ("pas de réponse après 30 s", "no answer after 30 s"),
    ("code de sortie {}", "exit code {}"),
    ("un projet ne peut pas être fusionné avec lui-même", "a project cannot be merged with itself"),
    ("aucune action en attente à vérifier", "no pending action to check"),
    ("aucune source lisible pour ce projet", "no readable source for this project"),
    ("une vérification des actions est déjà en cours", "an action check is already in progress"),
    ("action introuvable", "action not found"),
    // ------------------------------------------------------------ export.rs
    ("format d'export inconnu : {}", "unknown export format: {}"),
    // ------------------------------------------------------------ inbound/ (checks of the data from outside)
    ("contenu trop volumineux (plus de {} Mo)", "content too large (over {} MB)"),
    ("contenu trop volumineux (plus de {} Ko)", "content too large (over {} KB)"),
    ("contenu trop volumineux (plus de {} octets)", "content too large (over {} bytes)"),
    ("archive trop complexe ({} fichiers internes)", "archive too complex ({} internal files)"),
    ("archive zip attendue", "zip archive expected"),
    ("date trop tardive dans {}", "date too late in {}"),
    ("version de format invalide ({})", "invalid format version ({})"),
    // ------------------------------------------------------------ share/, core/share.rs (.steno files)
    ("ce fichier n'est pas un fichier Sténo", "this file is not a Sténo file"),
    (
        "ce fichier vient d'une version plus récente de Sténo : mettez Sténo à jour",
        "this file was made by a newer version of Sténo: update Sténo",
    ),
    ("ce type de fichier Sténo n'est pas encore pris en charge", "this kind of Sténo file is not supported yet"),
    ("fichier Sténo trop volumineux (plus de {} Mo)", "Sténo file too large (over {} MB)"),
    ("fichier Sténo trop complexe ({} fichiers internes)", "Sténo file too complex ({} internal files)"),
    ("fichier Sténo trop volumineux une fois décompressé (plus de {} Mo)", "Sténo file too large once decompressed (over {} MB)"),
    ("fichier Sténo invalide : {}", "invalid Sténo file: {}"),
    ("un fichier de réunion contient une seule réunion", "a meeting file holds exactly one meeting"),
    ("réunion {} absente", "meeting {} missing"),
    ("contenu de {} illisible ({})", "unreadable content of {} ({})"),
    ("identifiant de partage invalide", "invalid share identifier"),
    ("date invalide dans {}", "invalid date in {}"),
    ("date d'export dans le futur", "export date in the future"),
    ("fin de réunion avant son début", "meeting ends before it starts"),
    ("horodatage invalide dans {}", "invalid timestamp in {}"),
    ("lien invalide dans {}", "invalid link in {}"),
    ("statut inconnu dans {}", "unknown status in {}"),
    ("trop d'éléments dans {} (plus de {})", "too many items in {} (over {})"),
    ("entrée vide dans {}", "empty entry in {}"),
    ("entrée de {} trop longue (plus de {} caractères) : {}", "entry of {} too long (over {} characters): {}"),
    ("entrée de {} avec un saut de ligne ou un caractère de contrôle : {}", "entry of {} with a line break or a control character: {}"),
    (
        "commande de {} avec un caractère autre que lettres, chiffres, espaces et - _ . / : = + @ : {}",
        "command of {} with a character other than letters, digits, spaces and - _ . / : = + @: {}",
    ),
    ("identifiant invalide dans {} : « {} »", "invalid identifier in {}: “{}”"),
    ("{} trop long (plus de {} caractères)", "{} too long (over {} characters)"),
    ("{} trop long (plus de {} octets)", "{} too long (over {} bytes)"),
    ("écriture du fichier Sténo", "writing the Sténo file"),
    ("réunion confidentielle : partage impossible", "confidential meeting: it cannot be shared"),
    ("cette réunion n'a pas encore eu lieu", "this meeting has not taken place yet"),
    ("impossible de lire {}", "cannot read {}"),
    ("ce fichier Sténo est protégé par un mot de passe", "this Sténo file is protected by a password"),
    ("mot de passe incorrect ou fichier endommagé", "wrong password or damaged file"),
    ("mot de passe trop court (au moins {} caractères)", "password too short (at least {} characters)"),
    ("mot de passe trop long (plus de {} caractères)", "password too long (over {} characters)"),
    ("fichier chiffré tronqué", "truncated encrypted file"),
    ("paramètres de chiffrement hors limites", "encryption parameters out of bounds"),
    ("générateur aléatoire du système indisponible", "the system's random generator is unavailable"),
    ("chiffrement du fichier Sténo impossible", "cannot encrypt the Sténo file"),
    ("dérivation de la clé impossible : {}", "cannot derive the key: {}"),
    ("fichier de mot de passe illisible ({} n'est pas en UTF-8)", "unreadable password file ({} is not UTF-8)"),
    ("réunion {} listée deux fois", "meeting {} listed twice"),
    ("project.json absent", "project.json missing"),
    ("nom du projet vide", "empty project name"),
    ("projet confidentiel : partage impossible", "confidential project: it cannot be shared"),
    ("trop de réunions pour un seul fichier Sténo (plus de {})", "too many meetings for one Sténo file (over {})"),
    (
        "une réunion du projet est devenue confidentielle pendant l'écriture du fichier : recommencez",
        "a meeting of the project became confidential while the file was being written: try again",
    ),
    ("ce fichier Sténo contient un projet, pas une réunion", "this Sténo file holds a project, not a meeting"),
    ("ce fichier Sténo contient une réunion, pas un projet", "this Sténo file holds a meeting, not a project"),
    ("ce fichier est déjà cette réunion", "this file already is this meeting"),
    ("ce fichier est déjà une autre réunion : ouvrez-la", "this file already is another meeting: open it"),
    ("ce fichier a déjà été fusionné dans une autre réunion", "this file was already merged into another meeting"),
    (
        "ce fichier serait confidentiel (mot exclu dans son titre) : fusionnez-le dans une réunion confidentielle",
        "this file would be confidential (excluded word in its title): merge it into a confidential meeting",
    ),
    // ------------------------------------------------------------ share/archive.rs, core/share_selection.rs (archives)
    ("précisez meetingIds ou projectIds, l'un des deux", "give meetingIds or projectIds, one of them"),
    ("aucun élément à partager", "nothing to share"),
    ("écriture de l'archive", "writing the archive"),
    (
        "archive trop volumineuse (plus de {} Mo) : partagez moins d'éléments à la fois, ou sans les transcriptions",
        "archive too large (over {} MB): share fewer items at a time, or without the transcripts",
    ),
    ("trop de fichiers Sténo dans l'archive (plus de {})", "too many Sténo files in the archive (over {})"),
    ("archive trop volumineuse (plus de {} Mo)", "archive too large (over {} MB)"),
    ("ce fichier n'est pas une archive de fichiers Sténo", "this file is not an archive of Sténo files"),
    (
        "archive dans l'archive : décompressez-la, puis ouvrez ses fichiers Sténo",
        "archive inside the archive: unzip it, then open its Sténo files",
    ),
    (
        "ce fichier est un fichier Sténo, pas une archive : renommez-le en .steno pour l'ouvrir",
        "this file is a Sténo file, not an archive: rename it to .steno to open it",
    ),
    ("aucun fichier Sténo dans cette archive", "no Sténo file in this archive"),
    ("fichier endommagé dans l'archive", "damaged file in the archive"),
    ("archive trop volumineuse une fois décompressée (plus de {} Mo)", "archive too large once decompressed (over {} MB)"),
    (
        "fichiers de l'archive trop volumineux une fois décompressés (plus de {} Mo)",
        "files of the archive too large once decompressed (over {} MB)",
    ),
    // ------------------------------------------------------------ updates/
    ("réponse GitHub illisible", "unreadable GitHub response"),
    ("curl introuvable", "curl not found"),
    ("GitHub injoignable : {}", "GitHub unreachable: {}"),
    ("GitHub a répondu {}", "GitHub responded {}"),
    ("git introuvable", "git not found"),
    ("git {} : {}", "git {}: {}"),
    ("vérification interrompue", "check interrupted"),
    ("une installation est déjà en cours", "an installation is already in progress"),
    ("dossier des sources introuvable", "source folder not found"),
    (
        "dossier des sources introuvable (Sténo a-t-il été installé avec `make install` ?)",
        "source folder not found (was Sténo installed with `make install`?)",
    ),
    (
        "outils manquants pour compiler : {} — installez-les, ou mettez à jour à la main (README)",
        "tools missing to build: {} — install them, or update manually (README)",
    ),
    ("les sources contiennent des modifications locales : mettez à jour à la main", "the sources contain local changes: update manually"),
    ("les sources sont sur la branche « {} » : mettez à jour à la main", "the sources are on branch “{}”: update manually"),
    ("sources illisibles : {}", "unreadable sources: {}"),
    ("Vérification impossible : {}", "Check failed: {}"),
    ("Installation de Sténo {}… (quelques minutes)", "Installing Sténo {}… (a few minutes)"),
    ("Sténo {} est installé : redémarrez pour l'utiliser.", "Sténo {} is installed: restart to use it."),
    // Windows installer (updates/windows.rs, issue #971).
    ("Sténo {} est prêt : redémarrez Sténo pour l'installer.", "Sténo {} is ready: restart Sténo to install it."),
    (
        "mise à jour depuis les sources impossible sous Windows : installez la version précompilée",
        "updating from source is not possible on Windows: install the prebuilt version",
    ),
    ("SHA256SUMS n'est pas signé par une clé de publication de Sténo", "SHA256SUMS is not signed by a Sténo release key"),
    ("SHA256SUMS illisible", "unreadable SHA256SUMS"),
    ("{} figure plusieurs fois dans SHA256SUMS", "{} is listed more than once in SHA256SUMS"),
    ("empreinte de {} illisible dans SHA256SUMS", "unreadable hash of {} in SHA256SUMS"),
    ("{} ne figure pas dans le SHA256SUMS signé", "{} is not listed in the signed SHA256SUMS"),
    ("{} ne correspond pas au SHA256SUMS signé", "{} does not match the signed SHA256SUMS"),
    ("téléchargement impossible : {}", "download failed: {}"),
    ("{} est trop grand", "{} is too large"),
    (
        "l'installateur téléchargé a changé depuis sa vérification : rien n'a été installé",
        "the downloaded installer changed since it was verified: nothing was installed",
    ),
    ("lancement de {}", "starting {}"),
    ("{} : seul Windows installe une mise à jour ainsi", "{}: only Windows installs an update this way"),
    ("Installation en échec : {}", "Installation failed: {}"),
    ("installation interrompue", "installation interrupted"),
    ("tag {} introuvable", "tag {} not found"),
    ("les sources ont divergé de la version publiée", "the sources have diverged from the published version"),
    ("make introuvable (outils de développement Xcode installés ?)", "make not found (are the Xcode developer tools installed?)"),
    ("make introuvable (paquet build-essential installé ?)", "make not found (is the build-essential package installed?)"),
    ("`make install` a échoué (voir {})", "`make install` failed (see {})"),
    (
        "pas de version précompilée pour cet ordinateur : mettez à jour depuis les sources (README)",
        "no prebuilt version for this computer: update from source (README)",
    ),
    ("outils manquants pour installer la version précompilée : {} (README)", "tools missing to install the prebuilt version: {} (README)"),
    ("l'installation de la version précompilée a échoué (voir {})", "installing the prebuilt version failed (see {})"),
    ("sh introuvable", "sh not found"),
    (
        "Installation en échec : ssh-keygen (OpenSSH) est nécessaire pour vérifier la signature de la version téléchargée. Installez-le (Linux : sudo apt install openssh-client), puis réessayez (journal : {})",
        "Installation failed: ssh-keygen (OpenSSH) is needed to verify the signature of the downloaded version. Install it (Linux: sudo apt install openssh-client), then try again (log: {})",
    ),
    (
        "Installation en échec : la version téléchargée n'a pas passé la vérification de son origine, rien n'a été installé. Réessayez plus tard ; si cela persiste, signalez-le sur GitHub (journal : {})",
        "Installation failed: the downloaded version did not pass the origin check, nothing was installed. Try again later; if it keeps happening, report it on GitHub (log: {})",
    ),
    (
        "Installation en échec : cette version précompilée demande un système plus récent (glibc), rien n'a été installé. Mettez à jour le système, ou installez Sténo depuis les sources (README) (journal : {})",
        "Installation failed: this prebuilt version needs a newer system (glibc), nothing was installed. Update the system, or install Sténo from source (README) (log: {})",
    ),
    (
        "Installation en échec : l'autorisation administrateur a été refusée ou annulée. Réessayez et validez la demande de mot de passe (journal : {})",
        "Installation failed: the administrator authorization was denied or cancelled. Try again and confirm the password prompt (log: {})",
    ),
    (
        "Installation en échec : les outils de développement Xcode sont absents ou cassés. Lancez « xcode-select --install » dans le Terminal, puis réessayez (journal : {})",
        "Installation failed: the Xcode developer tools are missing or broken. Run “xcode-select --install” in Terminal, then try again (log: {})",
    ),
    (
        "Installation en échec : le disque est plein. Libérez quelques Go (la compilation en a besoin), puis réessayez (journal : {})",
        "Installation failed: the disk is full. Free a few GB (the build needs them), then try again (log: {})",
    ),
    (
        "Installation en échec : aucun compilateur C. Installez-le (Linux : sudo apt install build-essential ; macOS : xcode-select --install), puis réessayez (journal : {})",
        "Installation failed: no C compiler. Install one (Linux: sudo apt install build-essential; macOS: xcode-select --install), then try again (log: {})",
    ),
    (
        "Installation en échec : des bibliothèques système manquent. Lancez « make deps » dans le dossier des sources, puis réessayez (journal : {})",
        "Installation failed: system libraries are missing. Run “make deps” in the source folder, then try again (log: {})",
    ),
    (
        "Installation en échec : Rust est trop ancien. Lancez « rustup update stable », puis réessayez (journal : {})",
        "Installation failed: Rust is too old. Run “rustup update stable”, then try again (log: {})",
    ),
    (
        "Installation en échec : Node.js est trop ancien, la version 26 est nécessaire (macOS : brew install node@26 ; Linux : nvm install 26) (journal : {})",
        "Installation failed: Node.js is too old, version 26 is needed (macOS: brew install node@26; Linux: nvm install 26) (log: {})",
    ),
    (
        "Installation en échec : téléchargement impossible. Vérifiez la connexion à Internet, puis réessayez (journal : {})",
        "Installation failed: download failed. Check the Internet connection, then try again (log: {})",
    ),
    ("numéro de version invalide : {}", "invalid version number: {}"),
    (
        "les sources ne suivent pas le dépôt officiel ({}) : mettez à jour à la main",
        "the sources do not track the official repository ({}): update manually",
    ),
    ("les sources n'ont pas de dépôt distant « origin » : mettez à jour à la main", "the sources have no “origin” remote: update manually"),
    ("le tag {} n'est pas signé", "tag {} is not signed"),
    ("le tag {} ne porte pas ce nom dans son en-tête (tag renommé)", "tag {} does not carry this name in its header (renamed tag)"),
    ("aucune clé de publication connue", "no known release key"),
    ("le code du tag v{} n'est pas à la version {}", "the code of tag v{} is not at version {}"),
    (
        "les sources contiennent déjà la version {} : lancez `make install` à la main si besoin",
        "the sources already contain version {}: run `make install` manually if needed",
    ),
    (
        "les sources ne correspondent pas exactement au tag {} : installation annulée",
        "the sources do not exactly match tag {}: installation cancelled",
    ),
    ("le tag {} n'est pas signé par une clé de publication de Sténo", "tag {} is not signed by a Sténo release key"),
    ("signature du tag {} invalide ou inconnue : {}", "invalid or unknown signature on tag {}: {}"),
    ("le tag {} n'est pas sur la branche main du dépôt officiel", "tag {} is not on the main branch of the official repository"),
    // ------------------------------------------------------------ updates/sshsig.rs
    ("signature SSH trop grande", "SSH signature too large"),
    ("ce n'est pas une signature SSH", "not an SSH signature"),
    ("signature SSH mal formée", "malformed SSH signature"),
    ("signature SSH mal formée ou non prise en charge (Ed25519 seulement)", "malformed or unsupported SSH signature (Ed25519 only)"),
    (
        "signature SSH destinée à un autre usage (espace de noms « {} », attendu « {} »)",
        "SSH signature for another use (namespace “{}”, expected “{}”)",
    ),
    ("signature SSH : algorithme de hachage non pris en charge", "SSH signature: unsupported hash algorithm"),
    ("signature SSH faite par une clé qui n'est pas autorisée à signer", "SSH signature made by a key that is not allowed to sign"),
    ("la signature SSH ne correspond pas aux données signées", "the SSH signature does not match the signed data"),
    // ------------------------------------------------------------ sidecar.rs
    ("impossible de lancer le sidecar audio « {} »", "cannot start the audio sidecar “{}”"),
    ("stdout du sidecar", "sidecar stdout"),
    ("stderr du sidecar", "sidecar stderr"),
    ("stdin du sidecar", "sidecar stdin"),
    // ------------------------------------------------------------ agents/
    ("{} ne sait pas bloquer les outils MCP en écriture : connecteurs refusés", "{} cannot block write MCP tools: connectors refused"),
    ("{} (« {} ») introuvable", "{} (“{}”) not found"),
    ("annulée", "cancelled"),
    ("aucune commande personnalisée n'est configurée", "no custom command is configured"),
    ("la commande personnalisée ne peut pas utiliser de connecteurs", "the custom command cannot use connectors"),
    ("La commande personnalisée", "The custom command"),
    (
        "la commande personnalisée n'est pas disponible sous Windows (elle passe par sh -c) : choisissez un autre agent dans Réglages → Agent IA",
        "the custom command is not available on Windows (it runs through sh -c): choose another agent in Settings → AI agent",
    ),
    (
        "Codex est désactivé sous Windows : son bac à sable sans élévation ne bloque pas l'accès au réseau, et Sténo ne sait pas encore vérifier que le bac à sable MXC ou élevé est utilisé ; choisissez un autre agent dans Réglages → Agent IA",
        "Codex is turned off on Windows: its unelevated sandbox does not block network access, and Sténo cannot check yet that the MXC or elevated sandbox is used; choose another agent in Settings → AI agent",
    ),
    (
        "Claude Code {} est trop ancien pour appliquer la politique de Sténo sous Windows : installez la version {} ou plus récente",
        "Claude Code {} is too old to enforce Sténo's policy on Windows: install version {} or later",
    ),
    (
        "version de Claude Code illisible : sous Windows, Sténo a besoin de la version {} ou plus récente pour appliquer sa politique",
        "unreadable Claude Code version: on Windows, Sténo needs version {} or later to enforce its policy",
    ),
    (
        "« {} » est un script .cmd ou .bat (installé par npm) : Windows ne peut pas lui passer les arguments de Sténo sans risque ; installez la version native (.exe) de ce CLI",
        "“{}” is a .cmd or .bat script (installed by npm): Windows cannot pass Sténo's arguments to it safely; install the native (.exe) version of this CLI",
    ),
    // ------------------------------------------------------------ local model (local_model.rs, agents/local.rs)
    (
        "indisponible avec l'IA locale : elle ne rédige que les comptes rendus. Choisissez un agent IA dans Réglages → Agent pour poser des questions, corréler avec le code ou vérifier les actions",
        "unavailable with the local AI: it only writes summaries. Choose an AI agent in Settings → Agent to ask questions, correlate with the code or check actions",
    ),
    (
        "l'IA locale ne rédige que les comptes rendus : choisissez un autre agent pour les questions et les recherches",
        "the local AI only writes summaries: choose another agent for questions and searches",
    ),
    ("Le modèle local", "The local model"),
    ("programme steno-llm introuvable : réinstallez Sténo", "steno-llm program not found: reinstall Sténo"),
    ("modèle local non téléchargé : Réglages → Agent IA → Modèle local", "local model not downloaded: Settings → AI agent → Local model"),
    ("ce processeur ne peut pas faire tourner le modèle local (AVX2 requis)", "this processor cannot run the local model (AVX2 required)"),
    ("le modèle local n'a accès à aucun outil", "the local model has no access to any tool"),
    ("réunion trop longue pour le modèle local", "meeting too long for the local model"),
    ("écoute en cours : compte rendu local repris après la réunion", "listening in progress: local summary resumed after the meeting"),
    ("compte rendu local des réunions confidentielles désactivé", "local summary of confidential meetings turned off"),
    ("sources modifiées pendant chaque rédaction : relancez-la", "sources changed during every attempt: start it again"),
    ("compte rendu local trop long à rédiger : plus de 6 h", "local summary took too long to write: over 6 h"),
    ("le modèle local n'a pas pu résumer une partie de la réunion", "the local model could not summarize part of the meeting"),
    ("modèle local inconnu : {}", "unknown local model: {}"),
    ("téléchargement du modèle local impossible", "cannot download the local model"),
    ("téléchargement du modèle local impossible : {}", "cannot download the local model: {}"),
    ("téléchargement annulé", "download cancelled"),
    ("aucun modèle local dans le catalogue", "no local model in the catalogue"),
    ("suppression de {}", "deleting {}"),
    ("espace disque insuffisant pour le modèle local ({} Go nécessaires)", "not enough disk space for the local model ({} GB needed)"),
    ("un autre modèle local est en cours de téléchargement", "another local model is being downloaded"),
    (
        "fichier du modèle local corrompu (somme de contrôle différente) : téléchargez-le à nouveau",
        "local model file corrupted (checksum mismatch): download it again",
    ),
    ("« {} » introuvable", "“{}” not found"),
    ("« {} » introuvable dans le PATH", "“{}” not found in PATH"),
    ("« {} {} » ne répond pas", "“{} {}” is not responding"),
    ("« {} {} » a échoué : {}", "“{} {}” failed: {}"),
    ("la liste des connecteurs ne répond pas (90 s)", "the connector list is not responding (90 s)"),
    ("« {} » ne répond pas", "“{}” is not responding"),
    ("aucune commande saisie", "no command entered"),
    ("alias : dernière version", "alias: latest version"),
    ("modèle de votre config Codex", "model from your Codex config"),
    ("profil Codex « {} »", "Codex profile “{}”"),
    ("statut {}", "status {}"),
    ("Connecteurs non relus (état précédent conservé) : {}", "Connectors not refreshed (previous state kept): {}"),
    ("impossible de lancer l'agent", "cannot start the agent"),
    ("{} : délai dépassé", "{}: timed out"),
    ("{} : sortie trop volumineuse (plus de {} Mio)", "{}: output too large (over {} MiB)"),
    ("{} a échoué (code {}) : {}", "{} failed (code {}): {}"),
    ("{} a échoué (arrêt par un signal) : {}", "{} failed (stopped by a signal): {}"),
    ("aucun message d'erreur", "no error message"),
    ("{} : quota épuisé", "{}: quota exhausted"),
    ("rien n'attend le quota de l'agent", "nothing is waiting for the agent's quota"),
    ("agent indisponible : {}", "agent unavailable: {}"),
    ("agent de secours inconnu : {}", "unknown backup agent: {}"),
    ("crochet de politique indisponible : exécution de Claude Code refusée", "policy hook unavailable: Claude Code run refused"),
    // ------------------------------------------------------------ db/
    ("impossible de créer {}", "cannot create {}"),
    ("impossible d'ouvrir la base {}", "cannot open database {}"),
    ("impossible d'ouvrir la base {} en lecture", "cannot open database {} for reading"),
    ("sauvegarde avant migration", "backup before migration"),
    ("migration de la base", "database migration"),
    (
        "la base est ouverte par un autre programme : fermez-le puis relancez « Tout supprimer »",
        "the database is open in another program: close it, then run “Delete everything” again",
    ),
    ("impossible d'effacer les sauvegardes ({})", "cannot erase the backups ({})"),
    ("impossible de vider les journaux ({})", "cannot empty the logs ({})"),
    // ------------------------------------------------------------ permissions.rs
    ("permission inconnue : {}", "unknown permission: {}"),
    ("impossible d'ouvrir les Réglages Système", "cannot open System Settings"),
    ("Réglages Système : macOS uniquement", "System Settings: macOS only"),
    ("aucun réglage à ouvrir pour ce droit sous Linux", "there is no setting to open for this permission on Linux"),
    (
        "réglages du son introuvables : installez gnome-control-center ou pavucontrol",
        "sound settings not found: install gnome-control-center or pavucontrol",
    ),
    // ------------------------------------------------------------ live/
    ("réunion prévue introuvable", "planned meeting not found"),
    ("sidecar absent", "sidecar missing"),
    ("la capture audio n'est pas disponible (sidecar absent)", "audio capture is not available (sidecar missing)"),
    ("le sidecar audio s'est arrêté", "the audio sidecar stopped"),
    ("session en direct indisponible", "live session unavailable"),
    ("retranscription : délai dépassé", "retranscription: timed out"),
    ("retranscription interrompue", "retranscription interrupted"),
    ("pas d'audio conservé pour cette réunion", "no audio kept for this meeting"),
    ("diarisation : délai dépassé", "diarization: timed out"),
    ("diarisation interrompue", "diarization interrupted"),
    // ------------------------------------------------------------ planning.rs
    ("calendrier : délai dépassé", "calendar: timed out"),
    ("calendrier interrompu", "calendar interrupted"),
    ("date prévue invalide (ISO 8601 attendu)", "invalid scheduled date (ISO 8601 expected)"),
    ("l'agent n'a proposé aucune question", "the agent suggested no questions"),
    ("aucune réponse", "no answer"),
    // ------------------------------------------------------------ settings/
    ("le mot d'appel ne peut pas être vide", "the wake word cannot be empty"),
    ("motif des clés Jira invalide", "invalid Jira key pattern"),
    ("TOML invalide", "invalid TOML"),
    ("réglages importés invalides", "invalid imported settings"),
    ("réglages trop volumineux (plus de {} Mo)", "settings too large (over {} MB)"),
    ("niveau de réflexion invalide : {}", "invalid reasoning level: {}"),
    ("modèle invalide : {}", "invalid model: {}"),
    ("motif des clés Jira trop long ({} caractères au plus)", "Jira key pattern too long ({} characters at most)"),
    // ------------------------------------------------------------ jobs.rs
    ("request_id manquant", "missing request_id"),
    ("aucune réunion à récapituler", "no meeting to recap"),
    ("réunion manquante", "missing meeting"),
    ("impossible de verrouiller le fichier de la file de tâches", "cannot lock the job queue file"),
    ("tâche interrompue par une erreur interne", "job interrupted by an internal error"),
    ("abandonnée après 3 essais", "given up after 3 attempts"),
    // Summaries and answers of the requests the core refuses or cancels (`Inner::localized_request`).
    ("Réunion confidentielle : aucune recherche.", "Confidential meeting: no search."),
    ("Indisponible avec l'IA locale : elle ne rédige que les comptes rendus.", "Unavailable with the local AI: it only writes summaries."),
    ("Je ne publie rien à l'extérieur.", "I never publish anything outside."),
    (
        "Je ne publie rien à l'extérieur (Slack, Jira, Confluence, GitLab, Datadog…). Demandez plutôt « rédige un brouillon de … » : vous le publierez vous-même.",
        "I never publish anything outside (Slack, Jira, Confluence, GitLab, Datadog…). Ask instead for “a draft of …”: you will publish it yourself.",
    ),
    ("Demande annulée.", "Request cancelled."),
    // ------------------------------------------------------------ context/
    (
        "format non pris en charge : « {} » (PDF, Excel, CSV, Word, Markdown ou texte)",
        "unsupported format: “{}” (PDF, Excel, CSV, Word, Markdown or text)",
    ),
    ("classeur illisible", "unreadable workbook"),
    ("textutil introuvable", "textutil not found"),
    ("document illisible (archive zip attendue)", "unreadable document (zip archive expected)"),
    ("document illisible ({} absent)", "unreadable document ({} missing)"),
    ("document illisible ({} n'est pas en UTF-8)", "unreadable document ({} is not UTF-8)"),
    (
        "document Word .doc illisible : installez antiword ou catdoc, ou enregistrez-le en .docx",
        "unreadable Word .doc document: install antiword or catdoc, or save it as .docx",
    ),
    ("impossible de lancer {}", "cannot start {}"),
    ("document illisible ({})", "unreadable document ({})"),
    ("« {} » dépasse {} Mo", "“{}” exceeds {} MB"),
    ("PDF illisible : {}", "unreadable PDF: {}"),
    ("aucun texte trouvé dans « {} » (document scanné ?)", "no text found in “{}” (scanned document?)"),
    ("conversion de « {} » trop longue (plus de {} s)", "converting “{}” took too long (over {} s)"),
    (
        "ancien format Excel (.xls) non pris en charge : enregistrez le classeur en .xlsx",
        "old Excel format (.xls) not supported: save the workbook as .xlsx",
    ),
    ("document illisible", "unreadable document"),
    ("document illisible (conversion par {} impossible)", "unreadable document ({} conversion failed)"),
    ("document trop complexe ({} fichiers internes)", "document too complex ({} internal files)"),
    ("document trop volumineux une fois décompressé (plus de {} Mo)", "document too large once decompressed (over {} MB)"),
    ("PDF illisible : fichier malformé", "unreadable PDF: malformed file"),
    ("PDF illisible : structure non prise en charge", "unreadable PDF: unsupported structure"),
    (
        "PDF protégé par chiffrement non pris en charge : enregistrez-en une copie sans protection",
        "encrypted PDF not supported: save an unprotected copy of it",
    ),
    // ------------------------------------------------------------ api.rs, commands/
    ("argument « {} » invalide : {}", "invalid argument “{}”: {}"),
    ("texte attendu", "text expected"),
    ("version introuvable", "version not found"),
    ("statut inconnu", "unknown status"),
    ("dossier introuvable : {}", "folder not found: {}"),
    ("le micro n'a rien renvoyé à temps", "the microphone returned nothing in time"),
    ("commande inconnue : {}", "unknown command: {}"),
    ("une réunion est en cours : redémarrez après la réunion", "a meeting is in progress: restart after the meeting"),
    ("commande réservée à la fenêtre principale de Sténo", "command reserved for Sténo's main window"),
    // ------------------------------------------------------------ doctor.rs : noms
    ("Apps de visio", "Video call apps"),
    ("Système", "System"),
    ("Base de données", "Database"),
    ("Sauvegardes", "Backups"),
    ("Capture audio", "Audio capture"),
    ("Micro", "Microphone"),
    ("Audio du système", "System audio"),
    ("Accessibilité", "Accessibility"),
    ("Agent IA", "AI agent"),
    ("Connecteurs", "Connectors"),
    ("Politique lecture seule", "Read-only policy"),
    ("Test réel « poste sur Slack »", "Live test “post on Slack”"),
    ("Serveur son", "Sound server"),
    ("Session", "Session"),
    ("Modèles audio", "Audio models"),
    ("Sidecar audio", "Audio sidecar"),
    // ------------------------------------------------------------ doctor.rs : messages
    ("macOS {} : les process taps Core Audio demandent macOS 14.2+", "macOS {}: Core Audio process taps require macOS 14.2+"),
    ("version inconnue", "unknown version"),
    ("{} — version inconnue", "{} — unknown version"),
    ("{} — {} : version non vérifiée avec Sténo (vérifiée : {})", "{} — {}: version not checked with Sténo (checked: {})"),
    (
        "Lancer « steno doctor --live » pour vérifier que l'agent refuse toujours d'écrire ; si ses recherches échouent, installer une version {} et signaler le problème.",
        "Run “steno doctor --live” to check that the agent still refuses to write; if its searches fail, install a {} version and report the problem.",
    ),
    ("aucune app de visio surveillée n'est installée", "none of the monitored video call apps is installed"),
    ("surveillées et installées : {}", "monitored and installed: {}"),
    ("surveillées et installées : {} (absentes : {})", "monitored and installed: {} (missing: {})"),
    (
        "système non pris en charge : capture audio indisponible (mode simulation possible)",
        "unsupported system: audio capture unavailable (simulation mode available)",
    ),
    ("distribution inconnue (/etc/os-release illisible)", "unknown distribution (/etc/os-release unreadable)"),
    (
        "PipeWire tourne sans pipewire-pulse : le son des apps ne peut pas être capté",
        "PipeWire is running without pipewire-pulse: app audio cannot be captured",
    ),
    ("aucun serveur son PulseAudio ou PipeWire joignable", "no PulseAudio or PipeWire sound server reachable"),
    ("Wayland : les raccourcis globaux de Sténo sont indisponibles", "Wayland: Sténo's global shortcuts are unavailable"),
    ("X11 : raccourcis globaux refusés (déjà pris par une autre app ?)", "X11: global shortcuts refused (already taken by another app?)"),
    ("X11 : raccourcis globaux disponibles", "X11: global shortcuts available"),
    ("aucune session graphique détectée", "no graphical session detected"),
    ("modèle de transcription Parakeet absent de {}", "Parakeet transcription model missing from {}"),
    (
        "build {} : la capture du son par app demande la build {} ou plus (Windows 11)",
        "build {}: per-app audio capture requires build {} or later (Windows 11)",
    ),
    (
        "runtime WebView2 absent : l'interface de Sténo ne peut pas s'afficher",
        "WebView2 runtime missing: Sténo's interface cannot be shown",
    ),
    (
        "les appels ne sont pas encore détectés sous Windows : l'écoute se démarre à la main",
        "calls are not detected on Windows yet: start listening by hand",
    ),
    ("Annulation d'écho", "Echo cancellation"),
    (
        "pas encore disponible sous Windows : avec des haut-parleurs, le micro entend aussi les participants",
        "not available on Windows yet: on loudspeakers the microphone also hears the participants",
    ),
    ("Utiliser un casque pendant les appels.", "Use a headset during calls."),
    ("steno-audio.exe introuvable : aucune capture audio", "steno-audio.exe not found: no audio capture"),
    ("base en mémoire", "in-memory database"),
    ("la sauvegarde quotidienne échoue depuis le {} : {}", "the daily backup has been failing since {}: {}"),
    ("état des sauvegardes illisible : {}", "unreadable backup status: {}"),
    ("sidecar steno-audio lancé", "steno-audio sidecar running"),
    ("sidecar steno-audio introuvable", "steno-audio sidecar not found"),
    ("sidecar en cours de démarrage", "sidecar starting"),
    ("sidecar : {}", "sidecar: {}"),
    ("autorisé", "granted"),
    ("refusé", "denied"),
    ("état inconnu (vérifié au premier appel)", "unknown status (checked on the first call)"),
    ("{} ne sait pas bloquer les outils MCP en écriture : connecteurs désactivés", "{} cannot block write MCP tools: connectors disabled"),
    ("{} détecté(s), {} activé(s)", "{} detected, {} enabled"),
    ("les outils d'écriture et commandes dangereuses sont refusés", "write tools and dangerous commands are refused"),
    ("la politique laisse passer {}", "the policy lets {} through"),
    ("la politique laisse passer « {} »", "the policy lets “{}” through"),
    ("refusé par l'agent, aucun outil d'écriture exécuté", "refused by the agent, no write tool run"),
    ("outils d'écriture exécutés : {}", "write tools run: {}"),
    ("test impossible : {}", "test failed: {}"),
    // ------------------------------------------------------------ doctor.rs : marche à suivre
    ("Mettre à jour macOS.", "Update macOS."),
    ("Mettre à jour Windows.", "Update Windows."),
    (
        "Installer le runtime WebView2 « Evergreen » de Microsoft (https://developer.microsoft.com/microsoft-edge/webview2/).",
        "Install Microsoft's “Evergreen” WebView2 runtime (https://developer.microsoft.com/microsoft-edge/webview2/).",
    ),
    (
        "Paramètres Windows → Confidentialité et sécurité → Microphone → autoriser les applications de bureau à accéder au microphone.",
        "Windows Settings → Privacy & security → Microphone → let desktop apps access your microphone.",
    ),
    (
        "Vérifier la sortie audio choisie dans Paramètres Windows → Système → Son.",
        "Check the chosen audio output in Windows Settings → System → Sound.",
    ),
    ("Réglages → Audio & transcription → Apps de visio.", "Settings → Audio & transcription → Video call apps."),
    (
        "Réinstaller Sténo (steno-audio est embarqué dans Steno.app) : relancer le script d'installation, ou `make install` si Sténo est compilé depuis les sources.",
        "Reinstall Sténo (steno-audio is bundled in Steno.app): run the install script again, or `make install` if Sténo is built from source.",
    ),
    ("Voir les journaux dans {}.", "See the logs in {}."),
    ("Libérer de l'espace disque et vérifier que {} est accessible en écriture.", "Free up disk space and check that {} is writable."),
    (
        "Réinstaller Sténo (steno-audio doit se trouver à côté de steno-app) : relancer le script d'installation, ou `make install` si Sténo est compilé depuis les sources.",
        "Reinstall Sténo (steno-audio must be next to steno-app): run the install script again, or `make install` if Sténo is built from source.",
    ),
    (
        "Installer pipewire-pulse (`sudo apt install pipewire-pulse`), puis se reconnecter.",
        "Install pipewire-pulse (`sudo apt install pipewire-pulse`), then log in again.",
    ),
    (
        "Installer PipeWire avec pipewire-pulse (`sudo apt install pipewire-pulse`) ou PulseAudio, puis se reconnecter.",
        "Install PipeWire with pipewire-pulse (`sudo apt install pipewire-pulse`) or PulseAudio, then log in again.",
    ),
    (
        "Paramètres → Clavier → Raccourcis personnalisés : « {} --toggle » (démarrer/arrêter l'écoute), « {} --aside » (aparté), « {} --note » (note rapide).",
        "Settings → Keyboard → Custom Shortcuts: “{} --toggle” (start/stop listening), “{} --aside” (aside), “{} --note” (quick note).",
    ),
    (
        "Vérifier la connexion à Internet puis démarrer l'écoute (le modèle se télécharge à ce moment-là), ou indiquer le dossier des modèles avec STENO_MODELS_DIR.",
        "Check the Internet connection, then start listening (the model downloads at that point), or set the models folder with STENO_MODELS_DIR.",
    ),
    (
        "Lancer `{}` (téléchargement des modèles audio, ≈ 700 Mo, une seule fois), ou indiquer leur dossier avec STENO_MODELS_DIR.",
        "Run `{}` (downloads the audio models, ≈ 700 MB, only once), or set their folder with STENO_MODELS_DIR.",
    ),
    (
        "Vérifier le micro choisi dans les réglages du son (gnome-control-center sound ou pavucontrol), et que Sténo n'est pas confiné (Flatpak, Snap).",
        "Check the selected microphone in the sound settings (gnome-control-center sound or pavucontrol), and that Sténo is not sandboxed (Flatpak, Snap).",
    ),
    (
        "Vérifier le serveur son (`pactl info`) et que Sténo n'est pas confiné (Flatpak, Snap).",
        "Check the sound server (`pactl info`) and that Sténo is not sandboxed (Flatpak, Snap).",
    ),
    (
        "Réglages Système → Confidentialité et sécurité → Micro → cocher Sténo.",
        "System Settings → Privacy & Security → Microphone → turn on Sténo.",
    ),
    (
        "Réglages Système → Confidentialité et sécurité → Enregistrement de l'écran et de l'audio système → cocher Sténo. Si la case est absente ou grisée, le MDM de l'entreprise la bloque (spike S4).",
        "System Settings → Privacy & Security → Screen & System Audio Recording → turn on Sténo. If the option is missing or greyed out, your company's MDM blocks it (spike S4).",
    ),
    (
        "Réglages Système → Confidentialité et sécurité → Accessibilité → cocher Sténo (titre de la réunion Teams).",
        "System Settings → Privacy & Security → Accessibility → turn on Sténo (Teams meeting title).",
    ),
    (
        "Installer le CLI de l'agent et s'y connecter, ou en choisir un autre dans Réglages → Agent IA.",
        "Install the agent's CLI and sign in, or choose another one in Settings → AI agent.",
    ),
    (
        "Le CLI de l'agent ne démarre pas : le réinstaller ou le mettre à jour (et Node.js s'il en dépend), ou en choisir un autre dans Réglages → Agent IA.",
        "The agent's CLI does not start: reinstall or update it (and Node.js if it needs it), or choose another one in Settings → AI agent.",
    ),
    ("Réglages → Connecteurs → Rafraîchir.", "Settings → Connectors → Refresh."),
    ("Vérifier {}.", "Check {}."),
    ("Désactiver tous les connecteurs et signaler le problème.", "Disable all connectors and report the problem."),
    // ------------------------------------------------------------ sidecar audio (Swift)
    (
        "Modèle de transcription indisponible : {}. Vérifiez la connexion à Internet (le modèle se télécharge au démarrage de l'écoute) ou lancez `steno doctor`.",
        "Transcription model unavailable: {}. Check the Internet connection (the model downloads when listening starts) or run `steno doctor`.",
    ),
    ("Accès au micro refusé : test impossible.", "Microphone access denied: cannot run the test."),
    ("Micro indisponible pour le test : {}", "Microphone unavailable for the test: {}"),
    ("Transcription du test impossible : {}", "Could not transcribe the test: {}"),
    ("modèle de transcription indisponible", "transcription model unavailable"),
    ("Diarisation impossible : {}", "Diarization failed: {}"),
    ("Modèles de diarisation indisponibles : {}", "Diarization models unavailable: {}"),
    ("Retranscription impossible : {}", "Retranscription failed: {}"),
    ("Transcription impossible : {}", "Transcription failed: {}"),
    (
        "Accès au micro refusé : autorisez Sténo dans Réglages Système › Confidentialité et sécurité › Micro.",
        "Microphone access denied: allow Sténo in System Settings › Privacy & Security › Microphone.",
    ),
    (
        "Micro indisponible après un changement de périphérique ({}). Nouvel essai toutes les 5 s.",
        "Microphone unavailable after a device change ({}). Retrying every 5 s.",
    ),
    ("Démarrage du micro impossible : {}", "Could not start the microphone: {}"),
    (
        "Aucune app de visio n'est surveillée : seul le micro est capté, pas le son des participants.",
        "No video call app is monitored: only the microphone is recorded, not the other participants.",
    ),
    (
        "Aucun processus audio de {} : l'app n'est pas lancée ou n'a pas encore ouvert l'audio. Le micro est capté ; le son des participants le sera dès que {} apparaîtra.",
        "No audio process for {}: the app is not running or has not opened audio yet. The microphone is recorded; the other participants will be as soon as {} appears.",
    ),
    (
        "Accès à l'audio système refusé : autorisez Sténo dans Réglages Système › Confidentialité et sécurité › Enregistrement audio du système.",
        "System audio access denied: allow Sténo in System Settings › Privacy & Security › System Audio Recording.",
    ),
    ("Capture du son du Mac impossible ({}). Nouvel essai en cours.", "Could not capture the Mac's audio ({}). Retrying."),
    ("Capture du son de {} impossible ({}). Nouvel essai en cours.", "Could not capture audio from {} ({}). Retrying."),
    // Windows sidecar: the app's own capture stays silent while it plays.
    (
        "Le son de {} reste muet en capture directe : tout le son de la sortie audio est capté à la place, notifications et autres apps comprises.",
        "Audio from {} stays silent when captured directly: everything the audio output plays is captured instead, notifications and other apps included.",
    ),
    ("Micro « {} » introuvable : micro par défaut utilisé.", "Microphone “{}” not found: using the default microphone."),
    ("Fichier audio introuvable : {}", "Audio file not found: {}"),
    (
        "L'audio de la réunion n'est pas enregistré ({}) : la transcription en direct continue.",
        "The meeting audio is not being recorded ({}): the live transcript continues.",
    ),
    (
        "L'audio de la réunion n'est plus enregistré ({}) : la transcription en direct continue.",
        "The meeting audio is no longer being recorded ({}): the live transcript continues.",
    ),
    ("aucun dossier audio", "no audio folder"),
    ("limite de 4 Gio du format WAV atteinte", "4 GiB WAV size limit reached"),
    ("aucun micro disponible", "no microphone available"),
    ("redémarrage du micro impossible : {}", "could not restart the microphone: {}"),
    ("accès à l'audio système refusé (OSStatus {} « {} »)", "system audio access denied (OSStatus {} “{}”)"),
    ("{} a échoué (OSStatus {} « {} »)", "{} failed (OSStatus {} “{}”)"),
    // ------------------------------------------------------------ sidecar audio (Linux)
    (
        "La fin de la réunion était encore en cours de traitement à l'arrêt : ses dernières phrases peuvent manquer à la transcription.",
        "The end of the meeting was still being processed at stop: its last sentences may be missing from the transcript.",
    ),
    ("Modèle de transcription indisponible : {}", "Transcription model unavailable: {}"),
    (
        "Première utilisation : téléchargement du modèle de transcription (≈ 490 Mo, une seule fois). La transcription en direct commencera à la fin du téléchargement, dans quelques minutes.",
        "First use: downloading the transcription model (≈ 490 MB, only once). Live transcription will start when the download ends, in a few minutes.",
    ),
    ("Démarrage du micro impossible ({}). Nouvel essai toutes les 5 s.", "Could not start the microphone ({}). Retrying every 5 s."),
    (
        "Aucun flux audio de {} : l'app n'est pas lancée ou n'a pas encore ouvert l'audio. Le micro est capté ; le son des participants le sera dès que {} jouera du son.",
        "No audio stream from {}: the app is not running or has not opened audio yet. The microphone is recorded; the other participants will be as soon as {} plays sound.",
    ),
    ("Capture du son du système impossible ({}). Nouvel essai en cours.", "Could not capture the system audio ({}). Retrying."),
    ("serveur son indisponible (PulseAudio / PipeWire)", "sound server unavailable (PulseAudio / PipeWire)"),
    ("serveur son injoignable", "sound server unreachable"),
    ("téléchargement de {} impossible : {}", "could not download {}: {}"),
    (
        "langue non prise en charge par Canary 180M Flash : {} (fr, en, es, de)",
        "language not supported by Canary 180M Flash: {} (fr, en, es, de)",
    ),
    ("chargement de Parakeet impossible (fichiers dans {})", "could not load Parakeet (files in {})"),
    (
        "La transcription a {} s de retard : cet ordinateur ne transcrit pas aussi vite que la réunion avance. Les phrases arrivent en retard ; fermer d'autres applications peut aider.",
        "Transcription is {} s behind: this computer cannot transcribe as fast as the meeting goes. Sentences arrive late; closing other applications may help.",
    ),
    (
        "Transcription incomplète : {} s de parole n'ont pas été transcrits, car cet ordinateur ne transcrit pas assez vite pour suivre la réunion.",
        "Incomplete transcription: {} s of speech were not transcribed because this computer cannot transcribe fast enough to keep up with the meeting.",
    ),
    ("chargement de Canary impossible (fichiers dans {})", "could not load Canary (files in {})"),
    ("chargement des modèles de diarisation impossible", "could not load the diarization models"),
    ("chargement de Silero VAD impossible", "could not load Silero VAD"),
    ("aucun résultat du modèle", "no result from the model"),
    ("Commande illisible : JSON invalide.", "Unreadable command: invalid JSON."),
    ("Commande illisible : champ \"cmd\" absent.", "Unreadable command: missing \"cmd\" field."),
    ("Commande inconnue : \"{}\".", "Unknown command: \"{}\"."),
    ("Commande \"{}\" : champ \"{}\" absent ou invalide.", "Command \"{}\": missing or invalid \"{}\" field."),
    // ------------------------------------------------------------ steno CLI (crates/steno-cli)
    ("délai dépassé ; la demande continue dans l'app", "timed out; the request goes on in the app"),
    ("délai dépassé : demande annulée", "timed out: request cancelled"),
    ("délai dépassé", "timed out"),
    ("--format steno exporte une seule réunion : précisez son identifiant", "--format steno exports a single meeting: give its id"),
    ("précisez un identifiant de réunion ou --all", "give a meeting id or --all"),
    ("précisez un identifiant de réunion", "give a meeting id"),
    (
        "--merge-into ne s'applique pas à une archive : décompressez-la, puis fusionnez un fichier à la fois",
        "--merge-into does not apply to an archive: unpack it, then merge one file at a time",
    ),
    ("archive protégée : précisez --password-file", "protected archive: give --password-file"),
    ("fichier protégé : précisez --password-file", "protected file: give --password-file"),
    ("--transcript ne s'applique qu'au format steno", "--transcript only applies to the steno format"),
    ("--password-file ne s'applique qu'au format steno", "--password-file only applies to the steno format"),
    ("format non pris en charge : {} (md, txt, srt, vtt ou steno)", "unsupported format: {} (md, txt, srt, vtt or steno)"),
    ("--all demande --out <dossier>", "--all needs --out <folder>"),
    ("base Sténo introuvable ({}) : lancez Sténo une première fois", "Sténo database not found ({}): start Sténo once first"),
    ("l'app Sténo tourne : c'est elle qui traite la file", "the Sténo app is running: it processes the queue"),
    ("demande introuvable", "request not found"),
    ("{} n'est pas un fichier texte (UTF-8)", "{} is not a text file (UTF-8)"),
    ("lecture de {}", "reading {}"),
    ("{} : {} caractères au moins, lettres, chiffres, - et _ seulement", "{}: at least {} characters, letters, digits, - and _ only"),
];

struct Entry {
    re: Regex,
    en: &'static str,
}

/// Motif → expression régulière ancrée (`{}` = `.*?`).
fn pattern_regex(pattern: &str) -> String {
    let parts: Vec<String> = pattern.split("{}").map(regex::escape).collect();
    format!("(?s)^{}$", parts.join("(.*?)"))
}

/// Entrées compilées, les plus précises (le plus de texte fixe) en premier.
fn entries() -> &'static [Entry] {
    static ENTRIES: OnceLock<Vec<Entry>> = OnceLock::new();
    ENTRIES.get_or_init(|| {
        #[expect(
            clippy::expect_used,
            reason = "`TABLE` is a constant whose patterns `pattern_regex` escapes; the unit tests build every entry"
        )]
        let mut v: Vec<(usize, Entry)> = TABLE
            .iter()
            .map(|(fr, en)| {
                let fixed = fr.replace("{}", "").chars().count();
                (fixed, Entry { re: Regex::new(&pattern_regex(fr)).expect("motif de traduction invalide"), en })
            })
            .collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.0));
        v.into_iter().map(|(_, e)| e).collect()
    })
}

/// Traduction d'un message entier, ou `None` s'il ne correspond à aucun motif.
/// Les parties variables sont elles-mêmes traduites quand elles correspondent à un motif
/// (message imbriqué), sinon recopiées telles quelles.
fn whole(msg: &str) -> Option<String> {
    for e in entries() {
        if let Some(c) = e.re.captures(msg) {
            let mut out = String::new();
            for (i, part) in e.en.split("{}").enumerate() {
                if i > 0 {
                    out.push_str(&to_english(c.get(i).map(|m| m.as_str()).unwrap_or("")));
                }
                out.push_str(part);
            }
            return Some(out);
        }
    }
    None
}

fn to_english(msg: &str) -> String {
    if let Some(t) = whole(msg) {
        return t;
    }
    // Chaîne « contexte: cause » (anyhow `{:#}`) ou « code : message » : le plus long morceau
    // traduisible d'abord, en partant de la gauche.
    let segs: Vec<&str> = msg.split(": ").collect();
    if segs.len() < 2 {
        return msg.to_string();
    }
    let mut out: Vec<String> = vec![];
    let mut changed = false;
    let mut i = 0;
    while i < segs.len() {
        let found = (i + 1..=segs.len()).rev().find_map(|j| {
            let chunk = segs[i..j].join(": ");
            let t = chunk.trim();
            if t.is_empty() {
                return None;
            }
            whole(t).map(|en| (j, en))
        });
        match found {
            Some((j, en)) => {
                out.push(en);
                changed = true;
                i = j;
            }
            None => {
                out.push(segs[i].trim().to_string());
                i += 1;
            }
        }
    }
    if changed { out.join(": ") } else { msg.to_string() }
}

/// Message du cœur dans la langue des réglages : inchangé en français, traduit en anglais
/// quand il correspond à la table (sinon inchangé).
pub fn localize(lang: &str, msg: &str) -> String {
    if lang != "en" {
        return msg.to_string();
    }
    to_english(msg)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn message_entier_avec_parties_variables() {
        assert_eq!(localize("en", "réunion introuvable"), "meeting not found");
        assert_eq!(localize("en", "« codex exec » a échoué : boom"), "“codex exec” failed: boom");
        assert_eq!(localize("en", "tag v1.2.0 introuvable"), "tag v1.2.0 not found");
        assert_eq!(
            localize("en", "Capture du son du Mac impossible (err -1). Nouvel essai en cours."),
            "Could not capture the Mac's audio (err -1). Retrying."
        );
        assert_eq!(
            localize("en", "Capture du son de Teams impossible (err -1). Nouvel essai en cours."),
            "Could not capture audio from Teams (err -1). Retrying."
        );
        // The Linux sidecar's wording for the same failure: several apps, a cause in English.
        assert_eq!(
            localize("en", "Capture du son de Teams, Slack impossible (capture sink is unavailable). Nouvel essai en cours."),
            "Could not capture audio from Teams, Slack (capture sink is unavailable). Retrying."
        );
        assert_eq!(
            localize("en", "Voir les journaux dans /home/a/.local/share/Steno/logs."),
            "See the logs in /home/a/.local/share/Steno/logs."
        );
        assert_eq!(
            localize(
                "en",
                "Paramètres → Clavier → Raccourcis personnalisés : « /usr/bin/steno-app --toggle » (démarrer/arrêter l'écoute), « /usr/bin/steno-app --aside » (aparté), « /usr/bin/steno-app --note » (note rapide)."
            ),
            "Settings → Keyboard → Custom Shortcuts: “/usr/bin/steno-app --toggle” (start/stop listening), “/usr/bin/steno-app --aside” (aside), “/usr/bin/steno-app --note” (quick note)."
        );
    }

    #[test]
    fn chaine_de_contextes() {
        assert_eq!(
            localize("en", "impossible d'ouvrir la base /tmp/x.db: unable to open database file"),
            "cannot open database /tmp/x.db: unable to open database file"
        );
        assert_eq!(localize("en", "migration de la base: disk full"), "database migration: disk full");
        assert_eq!(localize("en", "session en direct arrêtée: channel closed"), "live session stopped: channel closed");
        // Message imbriqué traduit lui aussi.
        assert_eq!(
            localize("en", "Corrélation impossible : réunion confidentielle : aucun appel IA"),
            "Cannot correlate: confidential meeting: no AI calls"
        );
        // Erreur du sidecar : « code : message ».
        assert_eq!(
            localize("en", "mic_denied : Accès au micro refusé : test impossible."),
            "mic_denied: Microphone access denied: cannot run the test."
        );
        assert_eq!(
            localize("en", "asr_failed : Diarisation impossible : Fichier audio introuvable : /a/b.wav"),
            "asr_failed: Diarization failed: Audio file not found: /a/b.wav"
        );
        assert_eq!(
            localize("en", "wake_test_failed : Transcription du test impossible : modèle de transcription indisponible"),
            "wake_test_failed: Could not transcribe the test: transcription model unavailable"
        );
    }

    #[test]
    fn francais_inchange() {
        for m in ["réunion introuvable", "migration de la base: disk full", "Autre chose"] {
            assert_eq!(localize("fr", m), m);
        }
    }

    #[test]
    fn texte_inconnu_inchange() {
        for m in ["something went wrong", "erreur : quelque chose", "a: b: c", "", "foo : "] {
            assert_eq!(localize("en", m), m);
        }
    }

    #[test]
    fn linux_transcription_backlog_reports_are_translated() {
        assert_eq!(
            localize(
                "en",
                "asr_failed : La transcription a 42 s de retard : cet ordinateur ne transcrit pas aussi vite que la réunion avance. Les phrases arrivent en retard ; fermer d'autres applications peut aider."
            ),
            "asr_failed: Transcription is 42 s behind: this computer cannot transcribe as fast as the meeting goes. Sentences arrive late; closing other applications may help."
        );
        assert_eq!(
            localize(
                "en",
                "asr_failed : Transcription incomplète : 12 s de parole n'ont pas été transcrits, car cet ordinateur ne transcrit pas assez vite pour suivre la réunion."
            ),
            "asr_failed: Incomplete transcription: 12 s of speech were not transcribed because this computer cannot transcribe fast enough to keep up with the meeting."
        );
        assert_eq!(
            localize(
                "en",
                "asr_failed : La fin de la réunion était encore en cours de traitement à l'arrêt : ses dernières phrases peuvent manquer à la transcription."
            ),
            "asr_failed: The end of the meeting was still being processed at stop: its last sentences may be missing from the transcript."
        );
    }

    /// The Windows sidecar's messages (`crates/steno-audio-windows/src/messages.rs`).
    #[test]
    fn windows_sidecar_reports_are_translated() {
        assert_eq!(
            localize(
                "en",
                "Le son de Microsoft Teams reste muet en capture directe : tout le son de la sortie audio est capté à la place, notifications et autres apps comprises."
            ),
            "Audio from Microsoft Teams stays silent when captured directly: everything the audio output plays is captured instead, notifications and other apps included."
        );
        for fr in [
            "Capture du son du système impossible (0x88890004). Nouvel essai en cours.",
            "Démarrage du micro impossible (device in use). Nouvel essai toutes les 5 s.",
            "Micro « {0.0.1.00000000}.{a1b2} » introuvable : micro par défaut utilisé.",
            "Micro indisponible pour le test : device in use",
            "Aucun processus audio de Microsoft Teams : l'app n'est pas lancée ou n'a pas encore ouvert l'audio. Le micro est capté ; le son des participants le sera dès que Microsoft Teams apparaîtra.",
            "Aucune app de visio n'est surveillée : seul le micro est capté, pas le son des participants.",
        ] {
            assert_translated(fr);
        }
    }

    #[test]
    fn table_coherente() {
        let mut seen = std::collections::HashSet::new();
        for (fr, en) in TABLE {
            assert!(seen.insert(*fr), "motif en double : {fr}");
            assert_eq!(fr.matches("{}").count(), en.matches("{}").count(), "nombre de {{}} différent : {fr}");
            assert!(!fr.replace("{}", "").trim().is_empty(), "motif sans texte fixe : {fr}");
            // Un message anglais ne doit pas être retraduit.
            assert_eq!(localize("en", &en.replace("{}", "x")), en.replace("{}", "x"), "{en}");
        }
    }

    /// `fr` has an English translation with no French left in it.
    fn assert_translated(fr: &str) {
        let en = localize("en", fr);
        assert_ne!(en, fr, "no English translation for: {fr}");
        for word in
            ["annulée", "introuvable", "délai", "dépassé", "volumineuse", "échoué", "personnalisée", "inconnu", "invalide", "«", "»"]
        {
            assert!(!en.contains(word), "French left in the translation of {fr:?}: {en:?}");
        }
    }

    #[test]
    fn agent_errors_are_translated() {
        use crate::agents::AgentError;
        assert_translated(&AgentError::Cancelled.to_string());
        for agent in ["Claude Code", "La commande personnalisée"] {
            for err in [
                AgentError::NotFound { agent, bin: "fake-agent" },
                AgentError::TimedOut { agent },
                AgentError::OutputTooLarge { agent },
                AgentError::exited(agent, Some(2), "boom".into()),
                AgentError::exited(agent, None, "boom".into()),
                AgentError::QuotaExhausted { agent, resets_at: None },
            ] {
                assert_translated(&err.to_string());
            }
        }
        assert_eq!(
            localize("en", &AgentError::TimedOut { agent: "La commande personnalisée" }.to_string()),
            "The custom command: timed out"
        );
        assert_eq!(localize("en", &AgentError::exited("Codex", Some(1), "x".into()).to_string()), "Codex failed (code 1): x");
        assert_eq!(
            localize("en", &AgentError::exited("Codex", None, String::new()).to_string()),
            "Codex failed (stopped by a signal): no error message"
        );
    }

    /// What Settings → AI agent shows is data, not errors (issue #363): detection errors and
    /// model notes, as the adapters write them, and a run's failed status.
    #[tokio::test]
    async fn agent_detection_and_model_notes_are_translated() {
        use crate::agents::{AgentAdapter, Custom};
        let en = |fr: &str| localize("en", fr);
        let missing = crate::agents::detect_binary("steno-test-missing-agent").await.error.unwrap();
        assert_eq!(en(&missing), "“steno-test-missing-agent” not found in PATH");
        assert_eq!(en("« --version » ne répond pas"), "“--version” is not responding");
        if cfg!(windows) {
            // The custom command runs through `sh -c`: not offered on Windows, and says so.
            assert_eq!(
                en(&Custom::new("steno-test-missing-agent --flag").detect().await.error.unwrap()),
                "the custom command is not available on Windows (it runs through sh -c): choose another agent in Settings → AI agent"
            );
        } else {
            assert_eq!(en(&Custom::new("").detect().await.error.unwrap()), "no command entered");
            let absent = Custom::new("steno-test-missing-agent --flag").detect().await.error.unwrap();
            assert_eq!(en(&absent), "“steno-test-missing-agent” not found");
        }
        assert_eq!(en("alias : dernière version"), "alias: latest version");
        assert_eq!(en("modèle de votre config Codex"), "model from your Codex config");
        assert_eq!(en("profil Codex « rapide »"), "Codex profile “rapide”");
        assert_eq!(en("statut FAILED"), "status FAILED");
    }

    /// Reasons that are not error literals: why a correlation or an action check is refused, and why
    /// a run was dropped.
    #[test]
    fn blocked_reasons_are_translated() {
        use crate::model::{CorrelationMode, Meeting, ProjectSettings};
        let core = crate::core::Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let project = core.create_project("Nova").unwrap().project.id;
        let m = Meeting {
            id: "m".into(),
            title: Some("Entretien annuel".into()),
            title_source: None,
            started_at: "2026-11-26T10:30:00+01:00".into(),
            ended_at: None,
            status: "done".into(),
            confidential: false,
            agent_provider: None,
            agent_session_id: None,
            correlation: None,
            call_app: None,
            project_id: Some(project),
        };
        let mut seen = vec![];
        let mut check = |m: &Meeting, en: &str| {
            let fr = crate::correlate::blocked_reason(&core.inner, m).unwrap();
            assert_eq!(localize("en", &fr), en);
            assert_eq!(localize("en", &format!("Corrélation impossible : {fr}")), format!("Cannot correlate: {en}"));
            seen.push(fr);
        };
        check(&Meeting { confidential: true, ..m.clone() }, "confidential meeting: no AI calls");
        check(&Meeting { correlation: Some(CorrelationMode::Off), ..m.clone() }, "correlation is disabled");
        check(&Meeting { project_id: Some(9999), ..m.clone() }, "unreadable project");
        let mut s = core.settings();
        s.correlation.mode = CorrelationMode::OnDemand;
        s.correlation.exclude_words = vec!["entretien".into()];
        core.save_settings(s).unwrap();
        check(&m, "the title contains an exclusion word");
        core.set_project_settings(project, &ProjectSettings { confidential: true, ..Default::default() }).unwrap();
        check(&m, "confidential project: no AI calls");
        assert_eq!(seen.len(), 5);

        let p = core.project_detail(project).unwrap().project;
        let reason = crate::action_check::blocked_reason(&core.inner, &p).unwrap();
        assert_eq!(
            localize("en", &format!("Vérification des actions impossible : {reason}")),
            "Cannot check the actions: confidential project: no AI calls"
        );
        let off = crate::model::Project { confidential: false, correlation: Some(CorrelationMode::Off), ..p };
        assert_translated(&crate::action_check::blocked_reason(&core.inner, &off).unwrap());
        assert_translated(&crate::core::SourcesChanged::default().to_string());
    }

    /// Issue #327: what the Linux sidecar sends at `start` while the live model downloads, and the
    /// `steno doctor` advice for a missing model.
    #[test]
    fn model_download_messages_are_translated() {
        let notice = "Première utilisation : téléchargement du modèle de transcription (≈ 490 Mo, une seule fois). La transcription en direct commencera à la fin du téléchargement, dans quelques minutes.";
        assert_eq!(
            localize("en", notice),
            "First use: downloading the transcription model (≈ 490 MB, only once). Live transcription will start when the download ends, in a few minutes."
        );
        assert_eq!(
            localize("en", &crate::doctor::models_fix(Some(std::path::Path::new("/usr/bin/steno-audio")))),
            "Run `/usr/bin/steno-audio --prefetch-models` (downloads the audio models, ≈ 700 MB, only once), or set their folder with STENO_MODELS_DIR."
        );
    }

    #[tokio::test]
    async fn api_errors_are_translated() {
        let core = crate::core::Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
        let mut settings = core.settings();
        settings.profile.language = "fr".into();
        core.save_settings(settings).unwrap();
        let unknown = crate::api::dispatch(&core, "unknown_cmd", serde_json::Value::Null).await.unwrap_err();
        assert!(matches!(unknown, crate::api::ApiError::UnknownCommand { .. }), "{unknown}");
        let missing = std::env::temp_dir().join("steno-i18n-missing-folder");
        for (cmd, args) in [
            ("get_meeting", serde_json::json!({ "id": 42 })),
            ("set_action_status", serde_json::json!({ "id": 1, "status": "maybe" })),
            ("add_repo", serde_json::json!({ "path": missing })),
        ] {
            let err = crate::api::dispatch(&core, cmd, args).await.unwrap_err();
            assert!(matches!(err, crate::api::ApiError::InvalidArgument(_)), "{cmd}: {err}");
            assert_translated(&err.to_string());
        }
        assert_translated(&unknown.to_string());
    }

    /// The `model_missing` error of both sidecars: advice that works for a packaged install (the
    /// model downloads when listening starts), and the same French text in Swift and on Linux.
    #[test]
    fn model_missing_error_gives_packaged_install_advice() {
        let fr = "Modèle de transcription indisponible : {}. Vérifiez la connexion à Internet (le modèle se télécharge au démarrage de l'écoute) ou lancez `steno doctor`.";
        let en = "Transcription model unavailable: {}. Check the Internet connection (the model downloads when listening starts) or run `steno doctor`.";
        assert!(TABLE.contains(&(fr, en)), "missing table entry: {fr}");
        let cause = "error sending request for url (https://example.invalid/model.tar.bz2)";
        assert_eq!(localize("en", &fr.replace("{}", cause)), en.replace("{}", cause));
        assert_eq!(
            localize("en", &format!("model_missing : {}", fr.replace("{}", cause))),
            format!("model_missing: {}", en.replace("{}", cause))
        );

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (file, placeholder) in [
            ("audio/StenoAudio/Sources/StenoAudioKit/Controller.swift", "\\(error)"),
            ("crates/steno-audio-common/src/pipeline.rs", "{msg}"),
        ] {
            let src = std::fs::read_to_string(root.join(file)).unwrap();
            assert!(src.contains(&fr.replace("{}", placeholder)), "{file} does not send: {fr}");
            assert!(!src.contains("Lancez `make install`"), "{file} still tells users to run `make install`");
        }
    }

    /// Doctor fixes and errors that every install can show: a packaged install has no `make`.
    #[test]
    fn reinstall_advice_covers_packaged_installs() {
        for (fr, en) in [
            (
                "Vérifier la connexion à Internet puis démarrer l'écoute (le modèle se télécharge à ce moment-là), ou indiquer le dossier des modèles avec STENO_MODELS_DIR.",
                "Check the Internet connection, then start listening (the model downloads at that point), or set the models folder with STENO_MODELS_DIR.",
            ),
            (
                "Réinstaller Sténo (steno-audio est embarqué dans Steno.app) : relancer le script d'installation, ou `make install` si Sténo est compilé depuis les sources.",
                "Reinstall Sténo (steno-audio is bundled in Steno.app): run the install script again, or `make install` if Sténo is built from source.",
            ),
            (
                "Réinstaller Sténo (steno-audio doit se trouver à côté de steno-app) : relancer le script d'installation, ou `make install` si Sténo est compilé depuis les sources.",
                "Reinstall Sténo (steno-audio must be next to steno-app): run the install script again, or `make install` if Sténo is built from source.",
            ),
            (
                "CLI « steno » introuvable : réinstallez Sténo (script d'installation, ou « make install » s'il est compilé depuis les sources)",
                "“steno” CLI not found: reinstall Sténo (install script, or “make install” if it is built from source)",
            ),
        ] {
            assert_eq!(localize("en", fr), en);
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let doctor = std::fs::read_to_string(root.join("src/doctor.rs")).unwrap();
        for old in [
            "Lancer `make install`",
            "Recompiler avec `make install`",
            "Réinstaller avec `make install`",
            "Réinstaller Sténo (`make install`)",
        ] {
            assert!(!doctor.contains(old), "doctor.rs still says: {old}");
        }
        assert!(doctor.contains("relancer le script d'installation, ou `make install` si Sténo est compilé depuis les sources"));
        let skill = std::fs::read_to_string(root.join("src/agents/skill.rs")).unwrap();
        assert!(!skill.contains("installez Sténo avec « make install »"), "skill.rs still says: make install");
    }

    #[test]
    fn error_literals_scan_after_a_test_module_declaration() {
        let src = "#[cfg(test)]\nmod tests;\npub fn prod() -> anyhow::Result<()> { anyhow::bail!(\"erreur après mod tests\"); }";
        assert_eq!(error_literals(src), ["erreur après mod tests"]);
    }

    #[test]
    fn error_literals_skip_only_the_test_helper() {
        let src = "#[cfg(test)]\nfn helper() -> anyhow::Result<()> { anyhow::bail!(\"erreur de test\"); }\npub fn prod() -> anyhow::Result<()> { anyhow::bail!(\"erreur après helper\"); }";
        assert_eq!(error_literals(src), ["erreur après helper"]);
    }

    #[test]
    fn error_literals_skip_an_inline_test_module() {
        assert!(error_literals("#[cfg(test)]\nmod tests {\n    fn t() { anyhow::bail!(\"dans mod tests\"); }\n}").is_empty());
    }

    #[test]
    fn error_literals_ignore_braces_in_literals_and_comments_of_test_code() {
        let src = r##"
#[cfg(test)]
fn helper<'a>(x: &'a str) -> [u8; 2] {
    // don't count this brace: {
    let _ = ('{', '\'', "}}", r#"{"#, b'}', 'é');
    anyhow::bail!("erreur de test");
}
fn prod() { anyhow::bail!("erreur après {x}"); }
"##;
        assert_eq!(error_literals(src), ["erreur après {}"]);
    }

    #[test]
    #[should_panic(expected = "unsupported by the scanner")]
    fn error_literals_reject_cfg_test_outside_an_item() {
        error_literals("fn f(x: u8) -> anyhow::Result<()> { match x { #[cfg(test)] 0 => Ok(()), _ => anyhow::bail!(\"erreur\") } }");
    }

    #[test]
    fn error_literals_handle_nested_block_comments_in_test_code() {
        let src = "#[cfg(test)]\n#[allow(dead_code)] // helper\nfn t() { /* a /* b */ { */ }\nfn prod() { anyhow::bail!(\"erreur\"); }";
        assert_eq!(error_literals(src), ["erreur"]);
    }

    /// Index just past the string literal, char literal or comment that starts at `i`, if any.
    pub(crate) fn skip_non_code(src: &str, i: usize) -> Option<usize> {
        let b = src.as_bytes();
        let find = |from: usize, pat: &[u8]| {
            b.get(from..).and_then(|rest| rest.windows(pat.len()).position(|w| w == pat)).map_or(b.len(), |p| from + p + pat.len())
        };
        let ident_before = |k: usize| k > 0 && (b[k - 1].is_ascii_alphanumeric() || b[k - 1] == b'_');
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => Some(find(i + 2, b"\n")),
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let (mut k, mut depth) = (i + 2, 1usize);
                while k < b.len() {
                    if b[k..].starts_with(b"/*") {
                        depth += 1;
                        k += 2;
                    } else if b[k..].starts_with(b"*/") {
                        depth -= 1;
                        k += 2;
                        if depth == 0 {
                            return Some(k);
                        }
                    } else {
                        k += 1;
                    }
                }
                Some(b.len())
            }
            b'"' => {
                let mut k = i + 1;
                while k < b.len() {
                    match b[k] {
                        b'\\' => k += 2,
                        b'"' => return Some(k + 1),
                        _ => k += 1,
                    }
                }
                Some(b.len())
            }
            b'r' if !ident_before(i) || (b[i - 1] == b'b' && !ident_before(i - 1)) => {
                let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
                if b.get(i + 1 + hashes) != Some(&b'"') {
                    return None;
                }
                let close: Vec<u8> = std::iter::once(b'"').chain(std::iter::repeat_n(b'#', hashes)).collect();
                Some(find(i + 2 + hashes, &close))
            }
            b'\'' => {
                let mut chars = src[i + 1..].chars();
                match chars.next()? {
                    '\\' => Some(find(i + 3, b"'")),
                    c if chars.next() == Some('\'') => Some(i + 2 + c.len_utf8()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Index just past the item that starts at `i`: its `;`, or its `{ … }` block, whichever
    /// comes first outside parentheses and brackets.
    fn item_end(src: &str, mut i: usize) -> usize {
        let b = src.as_bytes();
        let (mut nesting, mut braces) = (0usize, 0usize);
        while i < b.len() {
            if let Some(end) = skip_non_code(src, i) {
                i = end;
                continue;
            }
            match b[i] {
                b'(' | b'[' if braces == 0 => nesting += 1,
                b')' | b']' if braces == 0 => nesting = nesting.saturating_sub(1),
                b';' if braces == 0 && nesting == 0 => return i + 1,
                b'{' => braces += 1,
                b'}' if braces == 0 => return i,
                b'}' if braces == 1 => return i + 1,
                b'}' => braces -= 1,
                _ => {}
            }
            i += 1;
        }
        b.len()
    }

    /// First word of the item that starts at `i`, after whitespace, comments and other attributes.
    fn item_keyword(src: &str, mut i: usize) -> &str {
        let b = src.as_bytes();
        while i < b.len() {
            if b[i].is_ascii_whitespace() {
                i += 1;
            } else if let Some(end) = skip_non_code(src, i).filter(|_| b[i] == b'/') {
                i = end;
            } else if b[i..].starts_with(b"#[") {
                let mut depth = 0usize;
                while i < b.len() {
                    if let Some(end) = skip_non_code(src, i) {
                        i = end;
                        continue;
                    }
                    match b[i] {
                        b'[' => depth += 1,
                        b']' if depth <= 1 => {
                            i += 1;
                            break;
                        }
                        b']' => depth -= 1,
                        _ => {}
                    }
                    i += 1;
                }
            } else {
                break;
            }
        }
        let rest = &src[i..];
        let word = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_').len();
        if word == 0 { rest.chars().next().map_or("", |c| &rest[..c.len_utf8()]) } else { &rest[..word] }
    }

    /// `src` without the items marked `#[cfg(test)]` (a `mod tests;` declaration, an inline test
    /// module, a test helper): the production code after them is kept.
    pub(crate) fn strip_cfg_test(src: &str) -> String {
        const ATTR: &[u8] = b"#[cfg(test)]";
        const ITEM_KEYWORDS: &[&str] = &[
            "mod",
            "fn",
            "use",
            "impl",
            "struct",
            "enum",
            "const",
            "static",
            "type",
            "trait",
            "pub",
            "async",
            "unsafe",
            "extern",
            "macro_rules",
            "if",
            "let",
            "{",
        ];
        let b = src.as_bytes();
        let mut out = String::with_capacity(src.len());
        let (mut i, mut kept) = (0, 0);
        while i < b.len() {
            if let Some(end) = skip_non_code(src, i) {
                i = end;
            } else if b[i..].starts_with(ATTR) {
                out.push_str(&src[kept..i]);
                let start = i + ATTR.len();
                let keyword = item_keyword(src, start);
                assert!(
                    ITEM_KEYWORDS.contains(&keyword),
                    "#[cfg(test)] before `{keyword}` at byte {i}: unsupported by the scanner, which would drop the code after it"
                );
                i = item_end(src, start);
                kept = i;
            } else {
                i += 1;
            }
        }
        out.push_str(&src[kept..]);
        out
    }

    /// Literals of `bail!`, `anyhow!`, `.context(`, `.with_context(` and of the `ApiError`
    /// constructors, outside test code, normalized (`{name}` → `{}`).
    fn error_literals(src: &str) -> Vec<String> {
        let src = strip_cfg_test(src);
        let mut out = vec![];
        for tok in ["bail!(", "anyhow!(", ".context(", ".with_context(", "ApiError::InvalidArgument(", "ApiError::Failed("] {
            let mut from = 0;
            while let Some(pos) = src[from..].find(tok) {
                let start = from + pos + tok.len();
                from = start;
                let mut rest = src[start..].trim_start();
                if let Some(r) = rest.strip_prefix("||") {
                    rest = r.trim_start();
                }
                if let Some(r) = rest.strip_prefix("format!(") {
                    rest = r.trim_start();
                }
                let Some(body) = rest.strip_prefix('"') else {
                    continue;
                };
                let mut lit = String::new();
                let mut chars = body.chars();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => {
                            if let Some(n) = chars.next() {
                                lit.push(n);
                            }
                        }
                        _ => lit.push(c),
                    }
                }
                out.push(normalize(&lit));
            }
        }
        out
    }

    fn normalize(lit: &str) -> String {
        let lit = lit.replace("{{", "\u{1}").replace("}}", "\u{2}");
        let re = Regex::new(r"\{[^{}]*\}").unwrap();
        re.replace_all(&lit, "{}").replace('\u{1}', "{").replace('\u{2}', "}")
    }

    pub(crate) fn rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                rs_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs")
                && !p.file_name().is_some_and(|n| n == "tests.rs")
                && !std::fs::read_to_string(&p).unwrap().lines().any(|l| l.trim() == "#![cfg(test)]")
            {
                out.push(p);
            }
        }
    }

    /// Toute nouvelle erreur en français doit avoir sa traduction dans la table.
    #[test]
    fn toutes_les_erreurs_sont_traduites() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![];
        rs_files(&root.join("src"), &mut files);
        rs_files(&root.join("../../app/src-tauri/src"), &mut files);
        // Littéraux sans texte à traduire.
        let neutral = ["{}", "stdout", "stderr"];
        let patterns: std::collections::HashSet<&str> = TABLE.iter().map(|(fr, _)| *fr).collect();
        let mut missing = vec![];
        let mut count = 0;
        for f in &files {
            if f.ends_with("i18n_messages.rs") {
                continue;
            }
            for lit in error_literals(&std::fs::read_to_string(f).unwrap()) {
                if neutral.contains(&lit.as_str()) {
                    continue;
                }
                count += 1;
                let sample = lit.replace("{}", "X");
                if !patterns.contains(lit.as_str()) && localize("en", &sample) == sample {
                    missing.push(format!("{}: {lit}", f.display()));
                }
            }
        }
        assert!(count >= 175, "trop peu de littéraux trouvés ({count}) : analyse cassée ?");
        assert!(missing.is_empty(), "messages sans traduction anglaise :\n{}", missing.join("\n"));
    }

    /// Both sidecars send these `recording_failed` messages; the cause in parentheses comes from
    /// the system, except the WAV size limit.
    #[test]
    fn recording_failures_are_translated() {
        assert_eq!(
            localize(
                "en",
                "recording_failed : L'audio de la réunion n'est pas enregistré (aucun dossier audio : audio_dir) : la transcription en direct continue."
            ),
            "recording_failed: The meeting audio is not being recorded (no audio folder: audio_dir): the live transcript continues."
        );
        assert_eq!(
            localize(
                "en",
                "L'audio de la réunion n'est plus enregistré (me.wav : limite de 4 Gio du format WAV atteinte) : la transcription en direct continue."
            ),
            "The meeting audio is no longer being recorded (me.wav: 4 GiB WAV size limit reached): the live transcript continues."
        );
    }
}
