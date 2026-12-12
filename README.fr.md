<p align="center"><img src="app/src-tauri/icons/128x128.png" width="96" alt=""></p>

> [!IMPORTANT]
> **Sténo a déménagé vers [GetSteno/Steno](https://github.com/GetSteno/Steno).** Ce dépôt est
> archivé à la version 1.0.1, qui fait passer les applications installées au nouveau dépôt : les
> issues, les pull requests et les nouvelles versions sont là-bas.

# Sténo

*[English](README.md) · Français*

**Assistant de réunion qui tourne sur votre Mac ou votre ordinateur Linux (Debian, Ubuntu).**
Sténo transcrit vos appels (Teams, Slack, Zoom, Webex, Discord, FaceTime, Google Meet…) et vos
réunions en présentiel, rédige le compte rendu et répond à vos questions à la voix en cherchant
dans votre code, Jira, Confluence ou Datadog. Il utilise l'agent IA que vous avez déjà (Claude
Code, Codex, Gemini CLI, OpenCode…), avec votre abonnement, ou un modèle local qui fonctionne
hors ligne. L'audio et la transcription ne sortent jamais de votre ordinateur, et **Sténo ne
publie jamais rien** : il lit, vous publiez.

*Visite en une minute (sous-titres en français) :*

https://github.com/user-attachments/assets/105980e3-199a-4d61-aa63-8473f7afd498

![Compte rendu](docs/screenshots/detail-compte-rendu-clair.png)

## Où vont mes données ?

| Quoi | Où |
|---|---|
| Capture de l'audio et transcription | Sur votre ordinateur, toujours. |
| Réunions, comptes rendus, recherche, sauvegardes | Sur votre ordinateur (SQLite). Pas de serveur Sténo, pas de compte, pas de télémétrie. |
| Compte rendu, questions à la voix, liens avec votre code et vos outils | L'agent IA que vous choisissez : votre CLI d'agent (Claude Code, Codex, Gemini CLI…), qui envoie du texte à son éditeur selon ses conditions, ou l'**IA locale**, qui n'envoie rien. Du texte seulement, jamais d'audio. |
| Réunions confidentielles et apartés | Sténo ne les envoie jamais à une IA qui sort de votre ordinateur (agents qui peuvent lire votre disque : voir [Confidentialité](#confidentialité)). |

Transcrire une réunion peut demander le consentement des participants selon votre pays : Sténo
propose un message à coller dans le chat de l'appel. Détails dans
[Confidentialité](#confidentialité) et [`SECURITY.md`](SECURITY.md).

## Fonctionnalités

- **Écoute manuelle** : rien n'est enregistré sans votre action. Quand un appel commence dans
  une app de visio, Sténo le propose ; vous démarrez depuis la barre de menu, ⌃⌥S (Ctrl+Alt+S
  sous Linux) ou la fenêtre. Arrêt en un clic, au raccourci ou à la voix (« *OK Sténo, arrête l'écoute* ») :
  l'écoute s'arrête aussitôt. Sténo propose ensuite d'ajouter contexte et documents, et de rédiger
  le compte rendu maintenant ou plus tard ; sa fenêtre passe au premier plan quand l'arrêt vient
  d'ailleurs (barre de menu, îlot, raccourci, voix). Elle peut être désactivée, et une réunion
  confidentielle ne l'affiche pas. Arrêt par erreur ? « Reprendre l'écoute », dans cette fenêtre
  ou sur la page de la réunion, continue la même réunion, pendant 15 minutes après l'arrêt et tant
  qu'aucune autre n'a commencé.
- **Transcription en direct** sur votre ordinateur, avec votre voix (« Moi », micro) séparée de celle des
  autres (son de l'app de l'appel). Pause, micro coupé dans Sténo, suppression d'une phrase,
  filtre des phrases inventées sur du bruit. Votre vocabulaire (noms de services, d'équipe, de produits)
  corrige leur orthographe, et les sigles épelés sont écrits comme tels (« p d f » → « PDF », « plan b » → « plan B »).
- **Île** (macOS) : pendant l'écoute, une petite île noire en haut au centre de l'écran, fondue
  dans l'encoche de la caméra (une pastille sous la barre de menus sur les écrans sans encoche),
  montre que Sténo écoute et depuis combien de temps. Au survol : les
  dernières phrases (un clic ouvre la transcription en direct), Arrêter et Demander à Sténo. Masquée quand la fenêtre de Sténo est au premier
  plan, jamais de texte en aparté ni en réunion confidentielle ; désactivable dans Réglages → Audio.
- **Réunions en présentiel** : tout passe par le micro de l'ordinateur, les intervenants sont distingués
  en fin de réunion.
- **Retranscription de fin de réunion** avec un modèle plus précis et la langue imposée
  (celle de l'interface par défaut) : fini le mélange français/anglais du direct.
- **Intervenants** : identification en fin de réunion (« Intervenant 1, 2… »), renommables.
- **Import d'un enregistrement** : un fichier audio ou vidéo (WAV, MP3, M4A/AAC, MP4/MOV,
  OGG/Opus, FLAC…) devient une réunion : « Importer un enregistrement… » dans la fenêtre Réunions,
  ou le fichier déposé dessus, ou `steno import <fichier>`. Titre, date, projet, confidentialité et
  contexte sont demandés d'abord ; la transcription se fait sur votre ordinateur dans la langue du
  projet (sinon celle des réglages), intervenants distingués, et peut être annulée. Pas pendant
  l'écoute d'une réunion : importez une fois l'écoute arrêtée. Démarrer l'écoute annule un import
  en cours (une réunion en direct ne se refait pas, un import si) : Sténo le signale, et vous le
  relancez après la réunion. Le fichier n'est ni copié ni
  modifié, et aucun compte rendu n'est rédigé sans votre demande. Sous Linux, Opus et quelques
  autres codecs demandent `ffmpeg` (`sudo apt install ffmpeg` ; le paquet ne l'installe pas). Sous
  macOS, le FLAC dans Ogg et le WebM/Matroska ne sont pas pris en charge.
- **Réécouter une réunion** (facultatif, désactivé par défaut) : activez « Conserver l'audio de
  la réunion » avant ou pendant l'écoute (ou pour toutes les nouvelles réunions dans Réglages →
  Confidentialité), puis cliquez une phrase de la transcription pour l'entendre : lecture/pause,
  ±5 s, vitesse. Une seule piste compacte (votre micro et l'appel mélangés, environ 11 Mo par
  heure), apartés coupés, conservée sur cet ordinateur seulement : jamais dans un export, un
  fichier `.steno`, le serveur MCP ou un compte rendu, et jamais pour une réunion confidentielle.
  « Supprimer l'audio » sur la page de la réunion ; il part aussi avec la réunion et avec la
  durée de conservation des transcriptions. Les phrases reçues dans un fichier `.steno` fusionné
  n'ont pas d'audio. Prévenez les participants que la réunion est enregistrée.
- **Commandes vocales** : « *OK Sténo, cherche les erreurs Datadog sur ms-booking depuis
  hier* », reconnues même en pleine phrase, en français ou en anglais, ou en aparté (⌃⌥Espace maintenu ; sous Linux,
  Ctrl+Alt+Espace en bascule). Réponse courte en notification, réponse complète et sourcée
  dans l'app. Avec Claude Code, l'agent peut s'appuyer sur **vos skills** (Jira, Datadog,
  code…), toujours en lecture seule.
- **Compte rendu** : décisions, actions qui / quoi / échéance, questions ouvertes, points
  techniques, vos notes. Les apartés n'y figurent jamais.
- **Bloc-notes pendant la réunion** : tapez vos notes sur l'écran En direct pendant que Sténo
  écoute (ou dans l'îlot sur macOS). Chaque ligne est placée sur la chronologie de la
  transcription et enregistrée au fil de la frappe ; « Marquer ce moment » (⌘⇧M sur l'écran En
  direct, ⌃⌥M partout) ajoute une ligne sans rien taper. Le compte rendu suit vos titres et vos
  listes, donne plus de poids à vos notes et cite sous « Mes notes » le passage auquel chacune se
  rapporte. Les notes tapées pendant un aparté n'y figurent pas. Elles sont dans les exports
  Markdown et PDF, les fichiers `.steno` (avec la transcription) et la recherche.
- **IA locale pour les comptes rendus** (facultative, prise en charge en 1.0 ; les mesures sont dans
  [`docs/local-model.md`](docs/local-model.md)) : un modèle qui tourne
  sur votre ordinateur rédige les comptes rendus, sans connexion ni abonnement. Réglages → Agent IA
  → IA locale propose un catalogue de modèles (rapide, équilibré, meilleure qualité) avec leur
  taille de téléchargement, la mémoire nécessaire, leurs langues et leur licence, et ceux que
  cet ordinateur peut faire tourner avec une estimation du temps par réunion ; téléchargez celui
  que vous voulez (rien n'est téléchargé à l'installation), supprimez-le quand vous voulez. Elle
  ne rédige que les comptes rendus : comme agent par défaut, questions, corrélation,
  vérification des actions, état des projets et préparation des réunions sont grisés (choisissez
  un agent IA pour « Recherches » et « Notes » pour les garder). Elle tourne après la réunion,
  avec une priorité plus basse que la transcription.
- **Contexte et documents** : texte libre et documents joints (PDF, Excel, CSV, Word,
  Markdown… ; pas de PDF chiffré) pour orienter le compte rendu ; une section « ⚠️ Changements
  importants » signale ce qui contredit le contexte. Le compte rendu est rédigé quand vous le
  demandez. Réglages → Comptes rendus permet de le faire rédiger seul, tout de suite ou après un
  délai qui laisse le temps de les ajouter.
- **Préparation des réunions** : réunions à venir (prévues dans Sténo ou lues dans le
  calendrier : Calendrier de macOS ; sous Linux, GNOME Agenda / Evolution, comptes en ligne
  Google ou Microsoft 365, ou fichiers et adresses `.ics`), participants invités pour nommer les intervenants, et préparation
  guidée par l'IA (quelques questions, puis un contexte rédigé). Démarrer l'écoute à l'heure
  prévue reprend la réunion préparée.
- **Projets** : regroupez les réunions à la main (comité hebdomadaire, suivi d'un client…) et
  retrouvez au même endroit leurs réunions, comptes rendus, actions en attente et décisions.
  Chaque projet a un contexte de base (texte et documents de référence) et un format de compte
  rendu repris pour chacune de ses réunions ; choisissez le projet en démarrant l'écoute
  (Sténo présélectionne le plus probable ; aussi depuis la barre de menus et ⌘K) ou après, et
  filtrez réunions et actions par projet. Les réunions récurrentes déjà dans
  l'historique sont suggérées comme projets, à relire avant tout rattachement. Un projet peut
  fixer la langue de ses réunions (un client anglophone, par exemple) : transcription,
  retranscription et compte rendu. Chaque compte rendu d'un projet commence par « Depuis la
  dernière fois » : ce que sont devenues les actions et questions laissées ouvertes par les
  réunions précédentes (une action reprise en réunion n'est pas dupliquée). Régénérer un compte
  rendu garde votre avancement sur ses actions : celles cochées faites (même reformulées), celles
  notées pendant l'écoute, et une échéance qu'une réunion suivante a déplacée. Un projet peut
  aussi restreindre les réglages de Sténo pour ses réunions : dossiers lisibles et connecteurs,
  corrélation, conservation plus courte des transcriptions, ou toutes confidentielles. Il peut
  aussi utiliser un autre agent, modèle ou niveau de réflexion par usage (recherches, compte
  rendu, notes). Un projet s'exporte en modèle TOML et s'importe sur un autre ordinateur ou chez
  un collègue (sans dépôts, connecteurs ni documents ; l'import ne change jamais l'agent utilisé), et tout un projet s'exporte en un seul
  document Markdown (contexte, état, actions, décisions et tous les comptes rendus). Deux projets
  peuvent être fusionnés en un seul (un projet confidentiel, seulement dans un autre projet
  confidentiel), et la Recherche peut se limiter à un projet (la question à
  l'IA aussi). Pendant l'écoute d'une réunion de projet, « *Sténo, où en est l'action sur le verrou
  de créneau ?* » répond à partir des actions en attente du projet (avec leur vérification), de
  ses décisions valables et de son état.
  L'agent peut vérifier les actions en attente d'un projet, en lecture seule, dans ses dépôts
  et connecteurs : pour chacune, il propose un état avec sa preuve (changement fusionné, ticket
  fermé…), que vous confirmez ou écartez. Sténo ne ferme jamais une action tout seul.
  À la demande, l'agent rédige aussi un état du projet (où il en est, points d'attention,
  prochaines étapes), tenu à jour après chaque nouveau compte rendu et oublié quand une de ses
  réunions devient confidentielle, est supprimée ou change de projet (jusqu'au compte rendu
  suivant). Les actions en attente et les décisions de cette réunion ne sont plus envoyées non
  plus ; ce que disent déjà les comptes rendus enregistrés d'autres réunions y reste, sauf si vous
  les régénérez, et une échéance qu'elle a donnée à l'action d'une autre réunion reste aussi. L'agent peut aussi proposer une mise
  à jour du contexte de base, appliquée seulement si vous l'acceptez. Quand une réunion prend une
  décision qui en remplace une plus ancienne du projet, le compte rendu le signale et l'ancienne
  décision apparaît comme remplacée (vous pouvez indiquer qu'elle tient toujours). La série d'une
  réunion récurrente du calendrier peut être rattachée à un projet : ses prochaines occurrences le
  rejoignent d'elles-mêmes. Le contexte de
  base d'un nouveau projet se prépare avec quelques questions (objectif, interlocuteurs,
  échéances, vocabulaire, points d'attention). Avant une réunion, la page du projet et la
  préparation d'une réunion prévue affichent un brief : actions ouvertes (en retard d'abord, avec
  la vérification de l'agent), décisions de la dernière réunion et questions restées ouvertes.
  Quand l'écoute démarre dans une réunion d'un projet, une notification rappelle ses actions en
  retard. La page du projet permet aussi de poser une question à l'IA sur ses seules réunions
  (« qu'a-t-on décidé pour l'export ? »).
- **Formats de sortie** : standard, daily, point client, atelier, arbitrage, mail de synthèse,
  message Slack/Teams, et vos propres formats enregistrés sur l'ordinateur, écrits à la main
  ou déduits d'un compte rendu que vous aimez. Une réunion récurrente reprend le format choisi
  la dernière fois.
- **Corrélation** (désactivée, à la demande ou automatique) : le compte rendu est croisé avec
  vos dépôts et connecteurs.
- **Quota de l'IA épuisé** : quand la limite de votre abonnement est atteinte, le compte rendu (et
  la corrélation, l'état du projet, la vérification des actions) n'est pas perdu : il attend,
  toujours « en préparation », et repart seul à l'heure de réinitialisation donnée par l'agent
  (sinon après 15 min, 30 min, 1 h, puis toutes les 2 h), avec une notification claire et
  « Réessayer maintenant » sur la page de la réunion. Une question posée pendant une réunion échoue
  tout de suite avec un message clair. La transcription reste sur votre ordinateur, et rien n'est
  envoyé à un autre agent dans votre dos : la page de la réunion propose « Utiliser Codex pour ce
  compte rendu » parmi vos autres agents installés (cette fois seulement), et Réglages → Agent IA →
  « Agent de secours si le quota est épuisé » (désactivé par défaut) confie ces tâches à l'agent
  choisi. Jamais pour une réunion ou un projet confidentiel, et toujours avec la même politique en
  lecture seule.
- **Exports** : copie mise en forme pour Teams/Slack/mail, Markdown, PDF, transcription
  `.txt`, sous-titres `.srt` / `.vtt`, et un fichier `.steno` pour un autre utilisateur de Sténo
  (ci-dessous).
- **Extraits** : gardez seulement le moment important d'une réunion. Dans la transcription,
  « Choisir un passage » met une case à cocher devant chaque phrase (Espace en coche une,
  Maj+Espace toutes celles depuis la dernière cochée, Échap quitte) ; tapez un titre ou un
  commentaire facultatif puis « Enregistrer comme extrait ». Un moment marqué du bloc-notes en
  devient un aussi (son bouton dans l'onglet Notes : les phrases dites 30 s avant et après, son
  libellé pour titre). Les apartés ne peuvent jamais être choisis. Les extraits sont listés
  au-dessus de la transcription et dans l'onglet « Extraits » du projet, et la Recherche les
  trouve par leur titre. Chacun se copie ou s'enregistre en texte avec sa ligne de contexte
  (« Comité hebdomadaire, 12 mars 2026, 10:42–10:44 »), en Markdown, ou en fichier `.steno` (une
  courte réunion qui ne contient que ses phrases, protégeable par un mot de passe ; le
  destinataire l'ouvre comme tout fichier de réunion), se renomme ou se supprime. Quand l'audio
  de la réunion est conservé sur cet ordinateur, « Exporter l'audio… » enregistre aussi le passage
  en court fichier audio (`.m4a` sur macOS, `.ogg` sur Linux), seulement à votre demande et là où
  vous le choisissez : les apartés n'y sont jamais, et il n'est jamais mis dans le fichier `.steno`.
  Un extrait pointe vers ses phrases au lieu de les copier : une phrase retranscrite ou un intervenant
  renommé s'y voit. Supprimer une réunion ou la rendre confidentielle supprime ses extraits, et
  une réunion confidentielle n'en a aucun. Rien n'est envoyé nulle part : vous transmettez
  vous-même le texte ou le fichier.
- **Partager une réunion avec un autre utilisateur de Sténo** : dans le menu d'export d'une
  réunion, « Partager en fichier Sténo… » demande si la transcription en fait partie, puis
  enregistre un fichier `.steno` (compte rendu avec ses liens https vers le code et les outils,
  décisions, actions avec leur vérification, noms des participants et, si demandé, la transcription
  sans les apartés). En option, « Protéger par un mot de passe » chiffre le fichier (8 caractères
  au moins ; il ne peut pas être récupéré : transmettez-le au destinataire par un autre moyen que
  le fichier). La personne qui le reçoit double-clique dessus (macOS et Linux, aussi quand
  Sténo est déjà lancé) ou passe par Réunions → « Ouvrir un fichier Sténo… » (et saisit le mot de
  passe d'un fichier protégé) : une fenêtre montre
  ce qu'il contient (titre, date, nom de l'expéditeur tel qu'il l'a saisi, nombres, transcription
  ou non) et propose une nouvelle réunion (projet, confidentielle ou non) ou « Fusionner avec une
  réunion existante » : votre réunion du même moment est présélectionnée, ou vous choisissez une de
  vos réunions récentes (recherche par titre). Une fusion réunit les deux transcriptions dans l'ordre
  du temps sans les phrases entendues des deux côtés (les vôtres sont gardées), ajoute les
  décisions, actions et liens que vous n'avez pas encore, ne retire rien, garde le titre, le projet
  et la confidentialité de votre réunion, puis rédige un nouveau compte rendu comme « Régénérer »
  (seulement par l'IA locale pour une réunion confidentielle). Rien n'est écrit avant « Importer » ou
  « Fusionner ». Un fichier déjà importé ou fusionné ouvre sa réunion ; un export plus récent
  propose la mise à jour (pour un fichier fusionné : seul son nouveau contenu est ajouté). Même
  chose en ligne de commande : `steno export <id> --format steno [--transcript]
  [--password-file <fichier>]`, `steno import <fichier>.steno [--update] [--merge-into <id de
  réunion>] [--password-file <fichier>]` (le mot de passe sur la première ligne du fichier, jamais
  sur la ligne de commande).
  Jamais une réunion confidentielle ; rien n'est envoyé nulle part, vous transmettez le fichier
  vous-même.
- **Partager tout un projet** : sur la page d'un projet, « Partager le projet (fichier Sténo)… »
  enregistre un seul fichier `.steno` avec le modèle du projet (contexte de base, format, langue,
  réglages ; ni dépôts, ni connecteurs, ni documents) et ses réunions comme ci-dessus,
  transcriptions comprises si demandé, protégé par un mot de passe en option. Les réunions
  confidentielles sont laissées de côté et nommées avant l'écriture du fichier ; un projet
  confidentiel ne peut pas être partagé. La personne qui le reçoit l'ouvre comme un fichier de
  réunion : une fenêtre montre le projet, ses réunions (celles déjà présentes signalées),
  l'expéditeur, et propose de créer un nouveau projet (son modèle n'élargit jamais ses propres
  réglages) ou d'ajouter les réunions à un projet existant, confidentiel ou non. Une réunion déjà
  présente n'est pas dupliquée ; un export plus récent est proposé en mise à jour ; un second
  fichier du même projet va dans le projet où est allé le premier. Un fichier de projet va dans un
  projet nouveau ou existant ; ses réunions ne sont pas fusionnées une à une avec des réunions
  existantes (seul un fichier de réunion l'est). En ligne de commande :
  `steno export-project <id> [--transcript] [--password-file <fichier>] [--out <dossier>]`, et
  `steno import` pour les deux sortes de fichiers.
- **Sélectionner plusieurs réunions ou projets pour les partager ou les supprimer d'un coup** :
  une case à cocher sur chaque ligne des listes Réunions et Projets, « Tout sélectionner » pour
  les lignes affichées (après recherche et filtres), Échap pour tout désélectionner. « Partager… »
  enregistre un fichier `.steno` par réunion (ou par projet, avec ses réunions), tous dans un même
  `.zip` : vous choisissez une seule fois si les transcriptions y vont, et pouvez donner un mot de
  passe pour tous les fichiers ; les réunions confidentielles, prévues ou en cours d'écoute et les
  projets confidentiels sont laissés de côté et nommés avant l'écriture de l'archive. Le
  destinataire ouvre le `.zip` par Réunions → « Ouvrir un fichier Sténo… » : une fenêtre liste
  chaque réunion ou projet qu'il contient (ceux déjà là sont signalés) et importe les nouveaux en
  un clic, les réunions dans le projet de son choix ou aucun, chaque projet dans un nouveau projet
  ou celui où il est déjà allé. La fusion reste une action fichier par fichier. Un double-clic sur
  un `.zip` ouvre l'outil d'archives du système ; chaque fichier `.steno` qu'il contient s'ouvre
  aussi seul. « Supprimer… » : une seule confirmation dit combien seront supprimés et nomme, avec
  la raison, ceux qui sont laissés de côté : une réunion en cours d'écoute ou pas encore eue ; pour
  les projets, le même choix que pour un seul (garder leurs réunions, sans projet, ou les supprimer
  aussi : vous tapez alors le nombre de réunions qui seront supprimées, comme le nom d'un projet
  pour le supprimer avec ses réunions), et un projet dont une réunion est en cours d'écoute est
  laissé de côté quand ses réunions seraient supprimées. Même chose en ligne de commande : `steno
  export-selection --meetings <id>… | --projects <id>… --out <dossier> [--transcript]
  [--password-file <fichier>]`, `steno import <fichier>.zip`, `steno meetings delete <id>… [--yes]`.
- **Historique** : recherche plein texte, décisions et actions, questions en langage naturel,
  et serveur MCP `steno mcp` (lecture seule) pour vos agents, qui expose aussi les projets (état,
  actions en attente avec leur vérification, décisions valables) et vos extraits, et filtre chaque
  outil par projet.
- **Sténo dans votre agent** : un skill et le serveur MCP installés en un clic dans Claude
  Code, Codex… (« *refais le compte rendu d'hier au format client* », « *quelles sont mes
  actions ouvertes ?* », « *où en est le projet Orion ?* », « *reste sur le projet Orion* »).
- Interface et comptes rendus en **français ou en anglais** (automatique selon le système) ;
  apparence claire, sombre ou automatique, avec treize thèmes qui colorent toute la fenêtre,
  barre latérale comprise (Sténo, Océan, Lagon, Forêt, Olive, Sable, Terre cuite, Pivoine,
  Crépuscule, Améthyste, Graphite, Contraste élevé, Minuit), chacun en version claire et
  sombre vérifiée pour garder des contrastes de lecture suffisants (WCAG AA ; AAA pour
  Contraste élevé). Treize icônes d'app au choix, ou celle assortie au thème (Réglages →
  Profil) : dans le Dock sur macOS tant que Sténo est ouvert, sur ses fenêtres sous Linux
  (selon le bureau ; GNOME sous Wayland garde l'icône d'origine).

## Prérequis

**Partout**
- Au moins un CLI d'agent installé et connecté : `claude`, `codex`, `gemini`, `opencode`…
  Utiliser Claude ou ChatGPT dans le navigateur ou leur application ne suffit pas : voir
  [Jamais utilisé Claude Code ni Codex ?](#jamais-utilisé-claude-code-ni-codex-).
  Claude Code et Codex sont pris en charge : vérifiés de bout en bout sur une vraie installation.
  Gemini CLI, OpenCode et Grok Build sont marqués « Expérimental » dans les Réglages, et leur
  lecture seule n'est pas garantie. Antigravity est expérimental aussi, et **peut écrire des
  fichiers** sur votre ordinateur malgré les réglages de lecture seule de Sténo : Sténo vous
  prévient quand vous le choisissez ([`docs/adapters.md`](docs/adapters.md)).
- Environ 2 Go d'espace disque pour les modèles audio.
- IA locale facultative pour les comptes rendus : 2 à 8 Go de plus pour le modèle téléchargé,
  et 8 à 18 Go de mémoire selon le modèle. Un Mac Apple Silicon rédige un compte rendu en
  quelques minutes ; sous Linux, elle tourne sur le processeur (avec AVX2, 2013 ou plus récent)
  et prend plus de temps (`steno doctor` donne une estimation).

**macOS** : macOS 14.2 ou plus récent. La version précompilée vise les Mac Apple Silicon ; un
Mac Intel compile depuis les sources (non testé).

**Linux** (Ubuntu 22.04+, Debian 12+) : bureau avec PipeWire (et `pipewire-pulse`, présent par
défaut sur Ubuntu et Debian récents) ou PulseAudio. Un processeur récent à 4 cœurs suffit : la
transcription tourne sur le CPU (environ dix fois plus vite que le temps réel). Le `.deb`
précompilé est pour amd64 et fonctionne sur toutes les versions citées (glibc 2.35 ou plus
récente) ; arm64 compile depuis les sources.

**Version précompilée seulement** : `curl` et `ssh-keygen` (OpenSSH, pour vérifier le
téléchargement), présents sur macOS, Debian et Ubuntu ; si `ssh-keygen` manque :
`sudo apt install openssh-client`. Aucun compte GitHub n'est nécessaire.

**Compilation depuis les sources seulement** :
- macOS : les outils de développement Xcode (`xcode-select --install`, Swift 5.10+) ;
- Linux : les paquets de compilation, installés par `make deps` (`build-essential`, `meson`,
  `clang`, `libwebkit2gtk-4.1-dev`, `libpulse-dev`…). Le `meson` d'Ubuntu 22.04 est trop
  ancien (0.63 ou plus récent est nécessaire) : lancez aussi `pipx install meson` ;
- les deux : Rust stable 1.94 ou plus récent (`rustup`), Node 26.13.1 ou plus récent (pour
  compiler l'interface) et CMake (il compile llama.cpp pour l'IA locale ; `brew install cmake`
  sur macOS, dans `make deps` sous Linux).

## Installation

### Jamais utilisé Claude Code ni Codex ?

Sténo a besoin de la version **en ligne de commande** de votre agent IA, installée et connectée
sur votre ordinateur. Si vous ne connaissez Claude ou ChatGPT que dans le navigateur ou leur
application, laissez cette application vous guider : collez-lui ce message.

```text
Aide-moi à installer Sténo sur mon ordinateur. Lis ce guide et suis-le étape par étape :
https://raw.githubusercontent.com/NakileSolutions/Steno/main/docs/install-with-an-ai-assistant.md
```

Le guide ([docs/install-with-an-ai-assistant.md](docs/install-with-an-ai-assistant.md), en
anglais, mais l'assistant vous répond dans votre langue) lui explique comment vérifier votre
ordinateur, installer le CLI de l'agent (Claude Code, Codex ou Gemini CLI) et vous y connecter,
installer Sténo et passer son premier lancement, une étape à la fois.

### Version précompilée (Mac Apple Silicon, Debian / Ubuntu amd64)

Ni Rust, ni Node, ni Xcode : le script d'installation télécharge la dernière version et vérifie
sa signature : le SHA-256 du paquet doit figurer dans le `SHA256SUMS` de la release, signé avec
la clé de publication (`ssh-keygen`). Le mainteneur signe chaque release sur son propre
ordinateur, après avoir vérifié que chaque paquet a bien été produit par le workflow de release
de ce dépôt, à partir du bon tag (attestation GitHub). Il l'installe ensuite :
- sur macOS, en signant l'app sur votre Mac avec l'identité locale « Steno Local Signing 2 », pour
  que les autorisations soient conservées d'une mise à jour à l'autre (macOS demande d'autoriser
  `codesign` à utiliser la clé : choisissez « Autoriser », pas « Toujours autoriser ») ;
- sur Linux, en installant le `.deb` avec `apt`.

```bash
curl -fsSL https://getsteno.app/install -o install.sh && sh install.sh
```

`https://getsteno.app/install` redirige vers le `install.sh` joint à la dernière version publiée
(<https://github.com/NakileSolutions/Steno/releases/latest/download/install.sh>, utilisable directement).
C'est [`scripts/install.sh`](scripts/install.sh) tel qu'au tag signé de la version, listé dans
son `SHA256SUMS` signé : lisez-le avant de le lancer si vous le souhaitez. Une version précise :
`sh install.sh 0.4.1`.

Ce qu'il installe : sur macOS, `/Applications/Steno.app` (`APP_DIR=…` pour changer) et le CLI
`~/.local/bin/steno` (`BIN_DIR=…`), puis les modèles de transcription ; sur Linux, le paquet
`steno` (app, CLI, entrée de menu), puis les modèles de transcription (environ 700 Mo, une seule
fois). Lancez ensuite Sténo, puis `steno doctor`. Avec le `.deb` seul (`apt install`), les modèles
sont téléchargés à la première réunion, qui le signale et transcrit dès qu'ils sont prêts ;
`steno-audio --prefetch-models` les télécharge à l'avance.

Pour compiler depuis les sources (contributeurs, Mac Intel, autres systèmes Linux), suivez les
sections ci-dessous.

### Pas à pas, pour les scripts et les agents IA

Les commandes exactes, avec une vérification après chaque étape. Chaque message d'échec dit ce
qui manque et comment l'installer.

1. **Prérequis** (version précompilée) :
   ```bash
   uname -sm                  # attendu : « Darwin arm64 » ou « Linux x86_64 »
   sw_vers -productVersion    # macOS seulement : 14.2 ou plus récent
   command -v curl ssh-keygen # les deux doivent être trouvés
   ```
   `ssh-keygen` absent (Debian / Ubuntu) : `sudo apt install openssh-client`.
2. **Installation** (sans question, sauf `sudo` sous Linux) :
   ```bash
   curl -fsSL https://getsteno.app/install -o install.sh && sh install.sh
   ```
   Le succès se termine par `✅ Sténo X.Y.Z is installed`. Si la vérification de la
   signature échoue, rien n'est installé. Sous macOS, une fin par `⚠️  Sténo X.Y.Z is installed, but its
   audio component (steno-audio) could not start` signifie que l'enregistrement ne fonctionnera pas :
   lancer `~/.local/bin/steno doctor`.
3. **Vérification** :
   ```bash
   ~/.local/bin/steno --version   # macOS (Linux : steno --version)
   ~/.local/bin/steno doctor      # ce qui manque encore (agent, autorisations, modèles…)
   ```
   Si `steno` est introuvable sur macOS, ajoutez `~/.local/bin` au `PATH`.
4. **Premier lancement** : ouvrez Sténo (macOS : `open /Applications/Steno.app`). L'assistant
   demande les autorisations macOS (micro, son du système) : seul l'utilisateur peut les
   accorder, dans les fenêtres affichées par macOS.

S'il n'y a pas de paquet précompilé pour la machine (Mac Intel, Linux arm64, autre
distribution), compilez depuis les sources : `git clone https://github.com/NakileSolutions/Steno.git steno && cd steno`,
puis `make deps` (Linux seulement) et `make install`. `make install` vérifie d'abord ses
prérequis et dit comment installer ceux qui manquent.

| Message | Solution |
|---|---|
| `ssh-keygen is needed` | `sudo apt install openssh-client`, puis relancer |
| `predates signed releases` | version publiée avant les sommes de contrôle signées : installer une version récente, ou `brew install gh` / `sudo apt install gh` |
| `verification failed` | rien n'a été installé ; réessayer plus tard, le signaler si cela persiste |
| `prebuilt packages are for Apple Silicon Macs only` / `for amd64 only` | compiler depuis les sources |
| `The Xcode developer tools are missing` | `xcode-select --install`, puis relancer |
| `Node.js … is too old` / `Node.js 26 is missing` | `brew install node@26` / `nvm install 26` |
| `Rust is missing` | `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \| sh`, nouveau terminal |
| `Missing: … Install the build packages: make deps` | `make deps` |

### macOS

```bash
git clone https://github.com/NakileSolutions/Steno.git steno && cd steno
make install     # compile le sidecar audio, l'interface et l'app, signature locale,
                 # installe /Applications/Steno.app et la CLI ~/.local/bin/steno,
                 # télécharge les modèles audio
open /Applications/Steno.app
```

L'app est compilée sur votre Mac, sans compte développeur Apple : macOS ne la bloque pas
puisqu'elle n'a pas été téléchargée. Elle est signée avec un certificat local créé une fois
dans votre trousseau (« Steno Local Signing 2 »), pour que les autorisations macOS (micro, audio
système…) soient conservées d'une mise à jour à l'autre. À chaque installation, macOS demande
d'autoriser `codesign` à utiliser cette clé : choisissez « Autoriser », pas « Toujours
autoriser » (voir `SECURITY.md`). Pour l'installer ailleurs : `make install APP_DIR=~/Applications`.

Au premier lancement, l'assistant vous guide : permissions macOS (micro, audio du système,
accessibilité facultative) ou, sous Linux, vérification du son et des raccourcis, choix et test de l'agent, dépôts lisibles, connecteurs, mot
d'appel et test vocal. Équivalent en ligne de commande : `steno init`. Diagnostic à tout
moment : `steno doctor`.

### Linux (Debian, Ubuntu)

```bash
git clone https://github.com/NakileSolutions/Steno.git steno && cd steno
make deps        # paquets de compilation (une fois, demande sudo)
make install     # compile le sidecar audio, l'interface et l'app, installe dans ~/.local
                 # (app, raccourci de bureau « Sténo », CLI ~/.local/bin/steno),
                 # télécharge les modèles audio (≈ 700 Mo)
```

Lancez « Sténo » depuis les applications. Rien n'est installé hors de votre dossier personnel
(`~/.local/lib/steno`, `~/.local/share/applications`, `~/.local/bin`) ; les données vont dans
`~/.local/share/Steno` et les modèles dans `~/.local/share/Steno/models`. Il n'y a pas
d'autorisation système à accorder : le micro et le son des apps de visio passent par le serveur
son de votre session.

Paquet Debian à la place : `make deb` produit `target/release/bundle/deb/Steno_<version>_*.deb`
(`sudo apt install ./target/release/bundle/deb/*.deb`) ; les modèles sont alors téléchargés au
premier lancement. C'est l'un ou l'autre : `make install` s'arrête quand le paquet `steno` est
installé (deux entrées « Sténo » dans le menu, et `~/.local/bin/steno` masquerait la CLI du
paquet). Désinstallez d'abord le paquet (`sudo apt remove steno` ; vos données dans
`~/.local/share/Steno` sont conservées), ou lancez `make install FORCE=1`. Installer le paquet
avec `scripts/install.sh` supprime une version compilée auparavant.

Particularités de Linux :
- **Apps de visio** : client Teams non officiel (Teams for Linux), Slack, Zoom, Webex, Discord
  (paquets .deb, Snap ou Flatpak) ; Teams et Meet dans un navigateur via l'entrée
  « Navigateur ». Sténo capte le son de l'app de l'appel seule, pas celui des autres apps.
- **Raccourcis globaux** : ils fonctionnent sous X11. Sous Wayland (session par défaut
  d'Ubuntu), créez-les dans Paramètres › Clavier › Raccourcis personnalisés avec les commandes
  que Sténo affiche (`steno-app --toggle`, `--aside`, `--note`, `--mark`). Le menu de l'icône et le
  raccourci de bureau proposent aussi ces actions.
- **Barre d'état** : sous GNOME, l'icône de Sténo demande l'extension « AppIndicator »
  (installée par défaut sur Ubuntu). L'icône, blanche sur un contour sombre, se lit sur les
  barres sombres comme claires (KDE Plasma, Xfce, MATE…) ; un point rouge indique que Sténo
  écoute.
- **Titre de l'appel** : lu sur les fenêtres X11 (les apps Electron passent souvent par
  XWayland) ; sinon la réunion prend le titre du calendrier ou un titre daté.
- **Calendrier** : celui de GNOME Agenda / Evolution (comptes en ligne compris) est lu
  automatiquement. Autres calendriers : une adresse ou un fichier `.ics` par ligne dans
  `~/.local/share/Steno/calendars.txt` (par exemple l'« adresse secrète au format iCal » d'un
  agenda Google, ou un calendrier Outlook publié). Les adresses doivent commencer par
  `https://` (ou `webcal://`) : une adresse en `http://` enverrait le lien secret en clair,
  elle est donc ignorée, avec un avertissement dans le journal ; une adresse `https://` qui
  redirige vers `http://` est refusée de la même façon. Sténo lit les 100 premières
  entrées et laisse de côté un calendrier de plus de 64 Mo. Les adresses sont relues en
  arrière-plan : une adresse qui ne répond pas garde sa dernière copie et ne retarde pas les autres.
- **Langues** : la retranscription de fin de réunion (Canary 180M Flash sous Linux) se fait en
  français, anglais, espagnol et allemand. Dans une autre langue, choisie dans les réglages ou par
  un projet, la réunion garde la transcription du direct ; le compte rendu suit toujours la langue
  du projet.
- **Haut-parleurs** : l'annulation d'écho (WebRTC) retire la voix des participants de votre
  micro quand le son sort par des haut-parleurs ; elle se désactive d'elle-même avec un casque.
- **Anciens fichiers Word `.doc`** (documents de contexte) : il faut `antiword` ou `catdoc`. Le
  `.deb` recommande `catdoc`, qu'`apt` installe par défaut ; sinon, `sudo apt install catdoc`.
  Les `.docx`, `.odt`, PDF et tableurs fonctionnent sans rien installer.

### Après l'installation

**Mises à jour** : Sténo vérifie sur GitHub si une nouvelle version est publiée et la signale
dans la barre latérale. « Installer » (Réglages → Mises à jour) procède alors de l'une de deux
façons, et il ne reste qu'à redémarrer :
- si vous avez compilé Sténo depuis les sources, il met vos sources sur la version publiée puis
  relance `make install`, en basse priorité (`nice`, et la classe disque « idle » sous Linux)
  pour qu'une réunion qui commence pendant la compilation ne soit pas ralentie ;
- si vous avez installé la version précompilée, il télécharge la nouvelle, vérifie sa
  signature et l'installe. Sur Mac, l'app est signée à nouveau
  avec votre identité locale ; sous Linux, `pkexec` demande votre mot de passe.

L'installation peut être automatique (hors réunion). À la main : `git pull && make install`,
`sh install.sh`, ou `steno update --install`.

**Passer d'une version compilée à la version précompilée** : si vos sources ne peuvent pas être
mises à jour (modifications locales, autre branche, outil de compilation manquant), Réglages →
Mises à jour propose d'installer la version précompilée à la place, après confirmation
(`steno update --install --prebuilt` en ligne de commande). Vous pouvez aussi lancer à tout
moment la commande d'installation ci-dessus. Les mises à jour suivantes passent ensuite par la
version précompilée. Vos réunions et vos réglages sont conservés ; sur Mac, l'app garde la même
identité de signature, donc ses autorisations aussi. Sous Linux, le script d'installation retire
l'ancienne version de `~/.local` (`lib/steno`, `bin/steno`, `bin/steno-app`, l'entrée du menu),
pour que le menu n'affiche pas Sténo en double.

**Lancement à l'ouverture de session** : l'assistant de premier lancement demande si Sténo
s'ouvre à l'ouverture de session (coché par défaut) ; vous pouvez le changer à tout moment dans
Réglages → Profil → Ouverture de session. Sténo démarre alors dans la barre des menus (barre
d'état sous Linux), sans fenêtre, et n'écoute pas tant que vous ne démarrez pas l'écoute.
L'entrée du système est `~/Library/LaunchAgents/Steno.plist` sur Mac et
`~/.config/autostart/Steno.desktop` sous Linux.

**Désinstaller** : décochez d'abord Réglages → Profil → Ouverture de session, ce qui retire cette
entrée (supprimer l'app la laisse en place). Si vous avez ajouté Sténo à votre agent
(`steno skill install`, ou les Réglages), lancez `steno skill uninstall` : il retire le skill de
`~/.claude/skills/steno` et `~/.agents/skills/steno`, et le serveur MCP `steno` de Claude Code,
Codex et Gemini CLI, qui sinon continueraient de lancer un serveur disparu (OpenCode : retirez-le
de sa configuration à la main). Quittez ensuite Sténo et supprimez-le : sur Mac,
`/Applications/Steno.app` et `~/.local/bin/steno` ; sous Linux, `sudo apt remove steno` pour le
paquet précompilé, ou pour une version compilée `~/.local/lib/steno`, `~/.local/bin/steno`,
`~/.local/bin/steno-app`, `~/.local/share/applications/steno.desktop`,
`~/.local/share/mime/packages/steno.xml` et les icônes `steno.png` de
`~/.local/share/icons/hicolor/*/apps/`. Depuis une copie des sources, `make uninstall` fait les
deux (le skill, puis ces fichiers). Si l'app n'est déjà plus là, supprimez l'entrée d'ouverture de
session à la main : `rm ~/Library/LaunchAgents/Steno.plist` (Mac) ou
`rm ~/.config/autostart/Steno.desktop` (Linux). Vos réunions, vos réglages et les modèles de
reconnaissance vocale restent dans `~/Library/Application Support/Steno/` et
`~/.local/share/Steno/` (Mac) ou `~/.local/share/Steno/` (Linux) : supprimez-les aussi pour tout
effacer, avec le cache (`~/Library/Caches/Steno` sur Mac, `~/.cache/Steno` sous Linux). Sur Mac,
l'identité « Steno Local Signing 2 » reste dans le trousseau de session (Trousseaux d'accès :
supprimez-la), et les autorisations accordées restent listées jusqu'à
`tccutil reset All app.getsteno.steno`.

**Si Sténo ne peut pas démarrer** (sa base ne s'ouvre pas : disque plein, ou base écrite par une
version plus récente après un retour à une version plus ancienne), il en donne la raison dans un
message, puis se ferme. Dans le second cas, vos données sont intactes : réinstallez la version
plus récente plutôt que de supprimer `steno.db`. Le détail est dans `steno.log`, dans
`~/Library/Application Support/Steno/logs/` sur Mac et `~/.local/share/Steno/logs/` sous Linux.

**Journaux** : `steno.log` (l'app) et `update.log` (les mises à jour) sont dans ce dossier
`logs/`. Leur taille reste bornée : au-delà de 10 Mo, le fichier est renommé en `steno.log.1`
(ou `update.log.1`), à la place du précédent, au démarrage suivant de Sténo (à la mise à jour
suivante pour `update.log`). Plus de détails dans le journal (`RUST_LOG=debug`) et toutes les
autres variables d'environnement lues par Sténo :
[`docs/environment-variables.md`](docs/environment-variables.md) (en anglais).

## Utilisation

| Où | Quoi |
|---|---|
| Barre de menu (barre d'état sous Linux) | Démarrer / arrêter l'écoute, réunion en présentiel, pause, micro coupé, dernières réponses, ouvrir Sténo |
| Fenêtre | Réunions (compte rendu, transcription, demandes, notes, contexte), Projets, En direct, Recherche, Décisions & actions, Réglages · zoom ⌘+ / ⌘− / ⌘0 (Linux : Ctrl) |
| Voix | « *OK Sténo, cherche / vérifie / note / résume / annule…* », « *OK Sténo, arrête l'écoute* » (français ou anglais ; mot d'appel et verbes réglables) |
| Raccourcis | ⌃⌥S démarrer/arrêter · ⌃⌥Espace aparté (maintenir) · ⌃⌥N note rapide · ⌃⌥M marquer ce moment dans les notes (Linux : Ctrl+Alt+…, ou `steno-app --toggle / --aside / --note / --mark` liés dans les réglages du bureau). Un raccourci impossible à enregistrer (pris par une autre app, mal écrit) est signalé une fois par une notification et n’est plus affiché dans le menu |
| CLI | `steno ask "qu'a-t-on décidé sur l'export ?"` · `steno export <id> [--format txt|srt|vtt]` · `steno export <id> --format steno [--transcript] [--password-file <fichier>] [--out <dossier>]` · `steno export-project <id> [--transcript] [--password-file <fichier>] [--out <dossier>]` · `steno import <fichier>.steno [--project <id>] [--confidential] [--update] [--password-file <fichier>]` · `steno import <fichier>.steno --merge-into <id de réunion>` · `steno export-selection --meetings <id>… | --projects <id>… --out <dossier> [--transcript] [--password-file <fichier>]` · `steno import <fichier>.zip [--project <id>] [--confidential] [--update] [--password-file <fichier>]` · `steno import <enregistrement> [--title <titre>] [--date <date>] [--project <id ou nom>] [--confidential] [--context <texte>]` · `steno meetings delete <id>… [--yes]` · `steno doctor` · `steno mcp` · `steno skill install` · toutes les commandes : [`docs/cli.md`](docs/cli.md) (en anglais) |

`steno ask` ne sort avec 0 que s'il a affiché une réponse : 1 quand il n'y en a pas (échec de
l'agent, demande annulée, délai dépassé), 3 quand la demande est refusée par principe (réunion ou
projet confidentiel, IA locale seule, publication à l'extérieur) ; `steno ask "…" > reponse.md && …`
s'arrête donc là.

Donner à votre agent l'accès aux réunions, en lecture seule : `steno skill install` (ou
Réglages → Agent → « Sténo dans votre agent »). Le skill est copié dans `~/.claude/skills` et
`~/.agents/skills`, et le serveur MCP `steno` est déclaré dans Claude Code, Codex et Gemini CLI ;
relancer la commande répare une déclaration qui pointe encore vers un ancien `steno` (après le
passage de `make install` au `.deb`, par exemple). Pour OpenCode, ajoutez à la main à sa
configuration un serveur MCP local qui lance `steno mcp` ([docs/adapters.md](docs/adapters.md)).
`steno skill uninstall` retire de nouveau le skill et le serveur.

### Réglages d'équipe

Une équipe peut partager une configuration de départ : vocabulaire de transcription, verbes de
la voix, mots qui tiennent une réunion à l'écart de la corrélation, titres de réunion exclus,
conservation plus courte. Partez de
[`docs/team-settings.example.toml`](docs/team-settings.example.toml) (valeurs inventées), ou
exportez les vôtres : Réglages → Import / export → « Générer le TOML », ou
`steno settings export reglages-equipe.toml`. Chaque membre l'importe depuis le même écran
(choisir le fichier ou coller son contenu) ou avec `steno settings import reglages-equipe.toml` ;
`steno settings show` affiche le résultat.

Le fichier ne contient ni chemin ni donnée personnelle. Un import ne change jamais votre nom,
votre rôle, votre apparence, votre thème, votre icône d'app, vos périphériques, vos raccourcis, votre dossier d'export, votre commande
d'agent personnalisée ni vos agents choisis, pas plus que vos choix de clé d'API, de mise à jour
automatique et de rappel du consentement. Le vocabulaire, les exclusions de corrélation et les
titres exclus s'ajoutent aux vôtres, sans rien retirer ; la conservation ne peut que raccourcir et
les budgets d'appels d'outils que baisser ; la corrélation automatique n'est jamais activée ; une
app de visio ajoutée par le fichier arrive désactivée. La langue de l'interface et le message de
consentement sont partagés quand le fichier les contient. Toutes les règles :
[`docs/contracts.md`](docs/contracts.md) §4 (en anglais).

## Confidentialité

- **L'audio ne quitte jamais votre ordinateur.** La transcription tourne en local. Les fichiers audio
  temporaires sont supprimés une fois la réunion traitée : après le compte rendu, réussi ou en
  échec, ou dès la fin d'une réunion confidentielle sans compte rendu local (rétention réglable, 0 jour par défaut).
  Seul l'audio que vous avez demandé à conserver pour réécouter une réunion reste plus longtemps
  (désactivé par défaut, réunion par réunion) : un fichier compact par réunion dans le dossier
  `audio/` à côté de la base (droits 600), sans les apartés, jamais pour une réunion
  confidentielle (la marquer confidentielle le supprime), supprimé avec la réunion, par la durée
  de conservation des transcriptions ou avec « Supprimer l'audio ». Il n'est dans aucun export,
  fichier `.steno`, outil MCP ni prompt ([`docs/decisions.md`](docs/decisions.md), D-004).
- **Tout est stocké localement** : base `~/Library/Application Support/Steno/steno.db` sur
  macOS, `~/.local/share/Steno/steno.db` sous Linux (droits 600). Pas de serveur Sténo, pas de télémétrie,
  pas de compte. Tous les fichiers et dossiers que Sténo garde, et ceux que vous pouvez ajouter pour
  le personnaliser : [`docs/files.md`](docs/files.md) (en anglais).
- **Tout supprimer** (Réglages → Confidentialité) efface les réunions, les projets, les dépôts
  et connecteurs enregistrés, les sauvegardes et les journaux, et réécrit la base pour qu'aucun
  texte supprimé n'y reste. Les réglages sont conservés ; les sessions de Claude Code et Codex sont nettoyées,
  pas l'historique des autres CLI d'agent (périmètre exact dans [`SECURITY.md`](SECURITY.md)).
- **Sauvegardes** (copies complètes de la base, droits 600) dans le dossier `backups/` à côté
  d'elle : une par jour d'utilisation, gardée 7 jours au plus (moins avec une rétention des
  transcriptions plus courte), et les deux dernières faites avant une mise à jour de la base.
  Quand vous supprimez une réunion, ou que la rétention supprime des transcriptions, Sténo les
  remplace dans la minute par une copie neuve qui ne les contient plus.
  Une sauvegarde qui échoue (disque plein…) n'empêche jamais la rétention ni la suppression des
  anciens fichiers audio ; vous êtes prévenu par une notification (une fois par jour) et
  `steno doctor` en donne la cause.
- **Supprimer une réunion** supprime aussi les sessions que Claude Code et Codex en ont gardées
  dans leur propre historique (`~/.claude/projects/`, `~/.codex/sessions/`) ; l'historique des
  autres agents n'est pas nettoyé (voir `SECURITY.md`).
- **Seul du texte est envoyé, et seulement à l'agent IA que vous avez choisi** : à votre
  demande, en fin de réunion pour le compte rendu, et pour la corrélation si vous l'activez.
  Il est traité selon les conditions de l'éditeur de cet agent. Avec l'**IA locale**, le
  compte rendu est rédigé sur votre ordinateur : rien n'est envoyé. Son modèle n'est téléchargé
  depuis Hugging Face que si vous le demandez (somme de contrôle vérifiée) ; elle n'a aucun
  outil, aucun accès au réseau et tourne dans un processus séparé.
- **Réunion confidentielle** (ou projet) : aucun appel à une IA qui quitte l'ordinateur, et elle
  est exclue des questions sur l'historique et de `steno mcp`. Avec un modèle local téléchargé,
  son compte rendu est rédigé sur votre ordinateur par l'IA locale seulement (Réglages →
  Confidentialité, « Compte rendu local pour les réunions confidentielles », activé par défaut ;
  désactivez-le pour n'avoir aucun compte rendu) ; jamais de corrélation, de question ni d'export
  automatique. Les réunions dont le titre contient « 1:1 », « RH »,
  « entretien » ou « perso » ne sont jamais corrélées (réglable). Cela porte sur ce que Sténo
  envoie, pas sur ce qu'un agent peut lire de lui-même : pendant une exécution pour une **autre**
  réunion, Codex, OpenCode, Grok Build, Antigravity ou une commande personnalisée peuvent lire la
  base de Sténo sur votre disque, et un texte glissé dans cette réunion peut les y pousser. Si cela
  compte pour vous, utilisez Claude Code (et l'IA locale pour les comptes rendus) : voir
  [`SECURITY.md`](SECURITY.md) (en anglais). Sténo affiche un avertissement quand vous choisissez
  l’un de ces agents, ou Gemini CLI, dont il ne limite pas non plus les lectures ; le choix n’est
  jamais bloqué. Antigravity peut aussi écrire des fichiers sur votre ordinateur, malgré les
  réglages de lecture seule de Sténo : Sténo vous en prévient quand vous le choisissez.
- **Réunions exclues** (Réglages → Confidentialité) : une réunion dont le titre contient l'un de
  ces mots est quand même transcrite, mais rendue confidentielle, jamais envoyée à une IA qui
  quitte l'ordinateur. Le titre
  est vérifié au démarrage et à chaque changement (fenêtre d'appel, événement du calendrier,
  renommage) ; un tel appel ne déclenche pas non plus la notification « appel détecté ».
- **Export automatique** (Réglages → Confidentialité, désactivé par défaut) : un fichier Markdown
  par réunion résumée, `<dossier>/<id de la réunion>.md`. Une réunion rendue confidentielle
  (directement ou par son projet) ou supprimée perd ce fichier ; les autres fichiers du dossier ne
  sont jamais touchés.
  **Format coffre de notes** (Obsidian et équivalents, désactivé par défaut, au même endroit) : des
  noms lisibles qui gardent un identifiant court, `2026-12-04 Comité hebdo [a1b2c3].md` ; un en-tête
  YAML (`date`, `project`, `participants`, `tags`, `duration` en minutes, `steno_id`) ; des liens
  `[[…]]` facultatifs vers le projet et les participants ; les actions en cases à cocher
  (`- [ ] qui: quoi (échéance)`, `- [x]` une fois faites) ; une décision qui en remplace une
  précédente le dit. Renommer une réunion ou son projet réécrit le fichier sous son nouveau nom ;
  une réunion confidentielle ou supprimée perd son fichier, retrouvé par l'identifiant court de
  son nom (jamais un fichier dont l'en-tête désigne une autre réunion). Changer de format réécrit
  les fichiers déjà écrits. Les titres de section suivent la langue de l'interface.
- **Les apartés** (raccourci maintenu) sont exclus du compte rendu, de l'export, de la
  recherche, de `steno mcp` et des notifications.
- **L'agent ne fait que lire** et ne reçoit pas les clés d'API de l'environnement qui le
  feraient passer de votre abonnement à la facturation à l'usage, sauf activation explicite.
  La limite de lecture aux dépôts cochés et le budget d'appels d'outils ne sont appliqués
  qu'avec Claude Code (tableau par agent dans [`SECURITY.md`](SECURITY.md#the-agent-only-reads), en anglais).
- **Prévenez les participants** que la réunion est transcrite : Sténo propose un message prêt
  à coller dans le chat de l'appel (dans la langue de l'interface tant que vous ne le modifiez pas). Selon votre pays et votre contexte, leur consentement peut
  être obligatoire (RGPD en Europe). Le rappel s'affiche sur l'écran En direct et dans le panneau de
  la barre de menu ; le masquer dans l'un le masque dans l'autre pour cette réunion. Un avis plus complet pour les invitations : [Prévenir les participants](#prévenir-les-participants).

Détails et signalement des failles : [`SECURITY.md`](SECURITY.md).

### Prévenir les participants

Selon votre pays et votre lieu de travail, les personnes que vous transcrivez doivent parfois être
prévenues avant (RGPD en Europe). Deux textes y aident, en français et en anglais :

- le **message court** pour le chat de l'appel (Réglages → Confidentialité → « Prévenir les
  participants », modifiable), que le rappel copie au début de chaque écoute ;
- l'**avis détaillé** ci-dessous, pour une invitation à la réunion : Réglages → Confidentialité →
  « Copier l'avis en français » / « Copier l'avis en anglais » le copie avec vos propres durées de
  conservation (les textes ci-dessous reprennent celles par défaut : audio temporaire supprimé après
  le traitement, transcriptions conservées jusqu'à ce que vous les supprimiez).

Adaptez-les à votre situation (par exemple une adresse de contact, ou ce qui se passe pour une
réunion confidentielle). Ils informent les participants ; ce n'est pas un avis juridique, et ils ne
remplacent pas les règles de votre organisation.

```text
Information : transcription de cette réunion

J’utilise Sténo, un assistant de réunion, pour transcrire cette réunion et en préparer le compte rendu.

- La transcription se fait sur mon ordinateur : l’audio ne le quitte jamais.
- Seul le texte est envoyé, et uniquement à l’assistant IA que j’ai choisi, pour rédiger le compte rendu.
- L’enregistrement audio temporaire est supprimé dès que la réunion est traitée. Je ne garde l’audio d’une réunion que si je choisis de pouvoir la réécouter ; il reste alors sur mon ordinateur.
- La transcription et le compte rendu restent sur mon ordinateur jusqu’à ce que je les supprime.
- Vous pouvez me demander de ne pas vous transcrire, ou de supprimer la transcription, le compte rendu et l’audio de cette réunion : il suffit de me le dire ou de m’écrire.
```

```text
Notice: this meeting is transcribed

I use Sténo, a meeting assistant, to transcribe this meeting and prepare its minutes.

- Transcription runs on my computer: the audio never leaves it.
- Only text is sent, and only to the AI assistant I chose, to write the minutes.
- The temporary audio recording is deleted as soon as the meeting is processed. I keep a meeting’s audio only if I choose to be able to play it back; it then stays on my computer.
- The transcript and the minutes stay on my computer until I delete them.
- You can ask me not to transcribe you, or to delete this meeting’s transcript, minutes and audio: just tell me or write to me.
```

## Architecture

```
audio/StenoAudio/   sidecar Swift : capture Core Audio (process tap de l'app de l'appel,
                     micro HAL), VAD Silero, ASR Parakeet v3 et Canary (FluidAudio),
                     diarisation → JSON lines
crates/steno-audio-linux/
                     sidecar Rust pour Linux, même protocole : capture PulseAudio / PipeWire
                     (flux de l'app de l'appel, micro), annulation d'écho WebRTC, VAD Silero,
                     ASR Parakeet v3 et Canary (sherpa-onnx), diarisation, calendrier EDS
crates/steno-audio-windows/
                     sidecar Rust pour Windows (préversion, pas encore essayé sur une vraie
                     machine) : capture WASAPI (processus de l'app de l'appel, micro), même chaîne
crates/steno-audio-common/
                     Rust : la partie de ces sidecars indépendante du système (protocole,
                     modèles, chaîne de traitement, filtres, annulation d'écho, WAV, import)
crates/steno-core/  Rust : SQLite (WAL + FTS5), file de tâches, mot d'appel, anti-écho,
                     adaptateurs d'agent, politique lecture seule, compte rendu, contexte
crates/steno-protocol/
                     Rust : types du protocole du sidecar, partagés par le cœur et le
                     sidecar Linux
crates/steno-llm/   assistant de l'IA locale (`steno-llm`, llama.cpp) : rédige les comptes
                     rendus hors ligne, bloc JSON contraint à son schéma
crates/steno-cli/   CLI `steno` : ask, doctor, init, export, mcp, serve, replay, simulate
app/src-tauri/       app Tauri 2 (barre de menu, notifications, raccourcis globaux)
app/ui/              interface Svelte 5 + Vite
agent/               consignes, procédures et skill de l'agent, politique lecture seule
fixtures/            réunion synthétique de 45 min, faux CLI d'agent et fichiers de référence du protocole du sidecar pour les tests
docs/                contrats entre composants, adaptateurs d'agent, spikes, passation
```

## Développement

```bash
make test        # Rust (unitaires, acceptation, perf), Swift (macOS), Vitest, Playwright
make serve       # interface + vrai cœur dans le navigateur : l'adresse affichée (http://127.0.0.1:4180/?backend=http&token=…)
make simulate    # rejoue la réunion d'exemple dans tout le pipeline (faux agent, dossier .dev-home)
make dev         # app avec rechargement à chaud, sidecar simulé, faux agent
cd app/ui && npm run dev   # l'interface seule, avec des données d'exemple
```

Les interfaces entre composants sont décrites dans [`docs/contracts.md`](docs/contracts.md),
les CLI d'agent dans [`docs/adapters.md`](docs/adapters.md), le plan initial dans
[`PLAN.md`](PLAN.md), l'état du projet dans [`docs/HANDOFF.md`](docs/HANDOFF.md).

Ce que Sténo 1.x garde stable pour vos scripts et vos outils (fichiers `.steno`, outils du
serveur MCP, CLI `steno`, réglages d'équipe, exports) et ce qui reste interne (backend HTTP,
protocole du sidecar, schéma de la base) : [`docs/contracts.md`, Compatibility](docs/contracts.md#compatibility)
(en anglais).

## FAQ

**Pourquoi l'installeur signe-t-il l'app sur mon Mac ?** Sténo n'a pas de compte développeur
Apple : l'app n'est pas notariée et macOS bloquerait une copie téléchargée. L'installeur vérifie
d'abord le paquet (son SHA-256 doit figurer dans le `SHA256SUMS` de la release, signé avec la clé
de publication une fois que le mainteneur a vérifié l'attestation GitHub du paquet), puis le signe
sur votre Mac avec un certificat créé une fois dans votre trousseau (« Steno Local Signing 2 »),
pour que macOS garde les autorisations micro et audio système d'une mise à jour à l'autre (si ce
certificat est inutilisable, il signe « ad hoc » et macOS redemande les autorisations après
chaque mise à jour). Voir
[Installation](#installation) et [`SECURITY.md`](SECURITY.md).

**Est-ce qu'il rejoint l'appel comme un robot ?** Non. Il écoute votre ordinateur : votre micro
et le son de l'application d'appel. Personne dans l'appel ne le voit, c'est pourquoi Sténo
propose un message pour prévenir les participants. Il ne capte que l'audio, jamais l'écran ni la
vidéo.

**Quels modèles de transcription ?** Parakeet v3 et Canary, exécutés sur votre ordinateur
(FluidAudio, avec la détection de voix Silero, sur macOS ; sherpa-onnx sur Linux). Ils sont
téléchargés une fois, à l'installation.

**Combien ça coûte ?** Sténo est gratuit (MIT). Les comptes rendus et les questions utilisent
l'abonnement de la CLI d'agent que vous avez déjà, ou l'IA locale, qui ne coûte rien. Sténo ne
transmet pas les clés d'API de l'environnement à l'agent : il ne le fait jamais passer à la
facturation à l'usage sans votre accord.

**Windows ?** Pas encore pris en charge : le portage est en cours. Un sidecar audio Windows
existe (`crates/steno-audio-windows` : capture WASAPI de l'application d'appel et du micro, mêmes
modèles de transcription, détection des appels et de leur titre, annulation d'écho) mais n'a
pas encore tourné sur une vraie machine. Ce que demande le portage, avec des mesures des
modèles de transcription sous Windows, est décrit dans
[`docs/spikes.md`, S6](docs/spikes.md#s6--windows-issue-946) (en anglais).

## Contribuer

Les contributions sont bienvenues : ouvrez une issue pour en discuter avant une grosse
modification, et lancez `make test` avant de proposer une pull request. La branche `main`
n'accepte que des pull requests dont la CI est verte et dont les commits sont **signés**
(GPG ou SSH). Le code, les commits, les pull requests et la documentation technique sont en
**anglais** (une partie des anciens documents et commentaires est encore en cours de traduction
depuis le français).

Comment contribuer : [`CONTRIBUTING.md`](CONTRIBUTING.md) (en anglais). Règles du projet, y compris pour les agents de développement (Claude Code,
Codex…) : [`AGENTS.md`](AGENTS.md). Chaque participant respecte le
[code de conduite](CODE_OF_CONDUCT.md) (en anglais). Publication d'une version : [`RELEASING.md`](RELEASING.md).

## Contributeurs

<a href="https://github.com/NakileSolutions/Steno/graphs/contributors">
  <img src="https://raw.githubusercontent.com/NakileSolutions/Steno/assets/contributors.svg" alt="Contributeurs de Sténo" />
</a>

## Licence

[MIT](LICENSE) © 2026 The Sténo contributors. Les modèles audio et les bibliothèques tierces ont
leur propre licence : voir [`NOTICE.md`](NOTICE.md).

---

<sub>Site : <a href="https://getsteno.app">getsteno.app</a></sub>
