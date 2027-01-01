//! Every row of the settings that the search in the navigation can find.
//!
//! A row takes its title, its description and its anchor from here, so the search and the
//! page cannot disagree. Rows that exist once per agent, project or device are not listed.

use crate::phone::System;
use crate::router::Section;
use rustycrew_i18n::{Text, text};

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub section: Section,
    /// The anchor of the row on its page. Unique.
    pub id: &'static str,
    pub title: Text,
    /// Empty when the title says it all.
    pub hint: Text,
}

macro_rules! entries {
    ($($name:ident = $section:ident, $id:literal, ($title:literal, $title_fr:literal), ($hint:literal, $hint_fr:literal);)+) => {
        $(pub const $name: Entry = Entry {
            section: Section::$section, id: $id, title: text!($title, $title_fr), hint: text!($hint, $hint_fr),
        };)+
        /// In the order of the pages.
        pub const ALL: &[&Entry] = &[$(&$name),+];
    };
}

entries! {
    NOTIFICATIONS = General, "notifications",
        ("Thread notifications", "Notifications des fils"),
        ("System alerts when a thread finishes, fails, or needs input or approval. Applies to this device while the page is hidden.", "Alertes du système quand un fil se termine, échoue, ou attend une réponse ou une autorisation. S’applique à cet appareil tant que la page est masquée.");
    NOTIFY_WAITING = General, "notify-waiting",
        ("Only when a thread needs you", "Seulement quand un fil a besoin de vous"),
        ("Approvals, questions and failures. Finished turns stay quiet.", "Autorisations, questions et échecs. Les tours terminés restent silencieux.");
    NOTIFY_IN_APP = General, "notify-in-app",
        ("In-app notifications", "Notifications dans l’application"),
        ("Show a toast when another thread finishes, fails, or needs input or approval while you are in another thread.", "Affiche un message quand un autre fil se termine, échoue, ou attend une réponse ou une autorisation pendant que vous êtes sur un autre fil.");
    NOTIFY_SOUND = General, "notify-sound",
        ("Sounds", "Sons"),
        ("A short sound when a thread finishes, fails, or needs input or approval. Applies to this device.", "Un son bref quand un fil se termine, échoue, ou attend une réponse ou une autorisation. S’applique à cet appareil.");
    NOTIFY_SOUND_TRY = General, "notify-sound-try",
        ("Try the sounds", "Essayer les sons"),
        ("One for a finished turn, one for a thread that needs you.", "Un pour un tour terminé, un pour un fil qui a besoin de vous.");
    PROJECT_ORDER = General, "project-order",
        ("Project order", "Ordre des projets"),
        ("Order of projects in the sidebar project picker and command palette.", "Ordre des projets dans le sélecteur de la barre latérale et dans la palette de commandes.");
    WORKING_SHELF = General, "working-shelf",
        ("Working section", "Section En cours"),
        ("Fold working and monitoring threads into a Working section.", "Range les fils au travail ou en surveillance dans une section En cours.");
    CONFIRM_UNPIN = General, "confirm-unpin",
        ("Unpin confirmation", "Confirmation de désépinglage"),
        ("Ask before unpinning a thread from the pinned section.", "Demander avant de retirer un fil de la section épinglée.");
    CONFIRM_ARCHIVE = General, "confirm-archive",
        ("Archive confirmation", "Confirmation d’archivage"),
        ("Require a second click on the inline archive action before a thread is archived.", "Exiger un second clic sur le bouton d’archivage de la liste avant d’archiver un fil.");
    CONFIRM_DELETE = General, "confirm-delete",
        ("Delete confirmation", "Confirmation de suppression"),
        ("Ask before deleting a thread and its chat history.", "Demander avant de supprimer un fil et son historique.");
    CONFIRM_TERMINAL = General, "confirm-terminal",
        ("Terminal close confirmation", "Confirmation de fermeture d’un terminal"),
        ("Ask before closing terminals and stopping their running processes.", "Demander avant de fermer des terminaux et d’arrêter leurs processus.");
    LANGUAGE = General, "language",
        ("Language", "Langue"),
        ("System follows the language of your browser or of your system. The page starts again when it changes.", "Système suit la langue de votre navigateur ou de votre système. La page redémarre quand elle change.");
    USAGE_USED = General, "usage-used",
        ("Show usage consumed", "Afficher la consommation"),
        ("Fill usage limit bars from 0% to 100% used instead of draining the remaining allowance.", "Les barres de limite se remplissent de 0 % à 100 % consommé au lieu de vider ce qui reste.");
    TIME_FORMAT = General, "time-format",
        ("Time format", "Format de l’heure"),
        ("System default follows your browser or OS clock preference.", "Celui du système suit la préférence d’horloge du navigateur ou du système.");
    KEEP_AWAKE = General, "keep-awake",
        ("Keep the computer awake", "Garder l’ordinateur éveillé"),
        ("The machine that runs RustyCrew does not fall asleep by itself while an agent works. Its screen may still turn off.", "La machine qui fait tourner RustyCrew ne se met pas en veille d’elle-même tant qu’un agent travaille. L’écran peut tout de même s’éteindre.");
    AGENT_TOOLS = General, "agent-tools",
        ("Give agents the RustyCrew tools", "Donner aux agents les outils RustyCrew"),
        ("Lets an agent list threads, hand work to another thread and schedule prompts.", "Permet à un agent de lister les fils, de confier du travail à un autre fil et de planifier des prompts.");
    DICTATION_KEY = General, "dictation-key",
        ("OpenRouter key", "Clé OpenRouter"),
        ("Kept on the machine in a file that only you can read. It is never shown again.", "Gardée sur la machine dans un fichier que vous seul pouvez lire. Elle n’est plus jamais affichée.");
    DICTATION_MODELS = General, "dictation-models",
        ("Models on offer", "Modèles proposés"),
        ("Reads the list from OpenRouter, with your key.", "Lit la liste chez OpenRouter, avec votre clé.");
    DICTATION_LIVE = General, "dictation-live",
        ("Model while you speak", "Modèle pendant que vous parlez"),
        ("Writes the words as they are said. OpenRouter counts the time it is connected, silence included.", "Écrit les mots au fur et à mesure. OpenRouter compte le temps de connexion, silences compris.");
    DICTATION_PIECES = General, "dictation-pieces",
        ("Model after a pause", "Modèle après une pause"),
        ("Writes each piece of sound when there is no live model or it does not answer.", "Écrit chaque morceau de son quand il n’y a pas de modèle en direct ou qu’il ne répond pas.");
    DICTATION_LANGUAGE = General, "dictation-language",
        ("Spoken language", "Langue parlée"),
        ("A code such as fr or en. Empty lets the model find out.", "Un code comme fr ou en. Vide, le modèle la détecte.");
    BROWSER_AGENTS = General, "browser-agents",
        ("Agents may use the browser", "Les agents peuvent utiliser le navigateur"),
        ("An agent can open pages in the panel of its thread, look at them and act on them. It asks first as its permission mode says, and only looks in plan mode. A project can say otherwise.", "Un agent peut ouvrir des pages dans le panneau de son fil, les regarder et agir dessus. Il demande d’abord selon son mode d’autorisation, et se contente de regarder en mode plan. Un projet peut en décider autrement.");
    BROWSER_LINKS = General, "browser-links",
        ("Links to localhost open in", "Ouvrir les liens localhost dans"),
        ("Links in messages and terminals to servers of the machine. Hold Ctrl or Cmd on a link in a message to use your own browser for once. Applies to this device.", "Liens des messages et des terminaux vers les serveurs de la machine. Maintenez Ctrl ou Cmd en cliquant un lien d’un message pour utiliser votre navigateur cette fois-là. S’applique à cet appareil.");
    BROWSER_SEARCH = General, "browser-search",
        ("Search engine", "Moteur de recherche"),
        ("For words typed in the address field of a page.", "Pour les mots tapés dans la barre d’adresse d’une page.");
    BROWSER_PATH = General, "browser-path",
        ("Browser program", "Programme du navigateur"),
        ("The path of a Chrome, Chromium, Edge or Brave on the machine, which gets a profile of its own. Empty takes the first one found.", "Le chemin d’un Chrome, Chromium, Edge ou Brave sur la machine, qui reçoit un profil à part. Vide, le premier trouvé est utilisé.");
    SHELL = General, "shell",
        ("Shell for terminals", "Shell des terminaux"),
        ("A path or a command name. Empty uses your login shell, or PowerShell on Windows.", "Un chemin ou un nom de commande. Vide, votre shell de connexion est utilisé, ou PowerShell sous Windows.");
    IMPORT_T3 = General, "import-t3",
        ("Import from T3 Code", "Importer depuis T3 Code"),
        ("Takes over its projects, agents, settings and keyboard shortcuts. A preview shows every change first.", "Reprend ses projets, ses agents, ses réglages et ses raccourcis clavier. Un aperçu montre d’abord chaque changement.");

    APP_NOTICES = General, "app-notices",
        ("Notifications on this phone", "Notifications sur ce téléphone"),
        ("News when a thread finishes, fails, or needs input or approval, also while the app is closed. RustyCrew then stays connected to your machines, shows that it does, and uses some battery all day. A machine that sleeps or that this phone cannot reach tells its news later.", "Des nouvelles quand un fil se termine, échoue, ou attend une réponse ou une autorisation, même quand l’application est fermée. RustyCrew reste alors connecté à vos machines, l’indique, et consomme un peu de batterie toute la journée. Une machine en veille ou injoignable depuis ce téléphone donne ses nouvelles plus tard.");
    APP_NOTICES_BLOCKED = General, "app-notices-blocked",
        ("Android blocks these notifications", "Android bloque ces notifications"),
        ("Allow notifications for RustyCrew in the settings of Android.", "Autorisez les notifications de RustyCrew dans les paramètres d’Android.");
    APP_NOTICES_WAITING = General, "app-notices-waiting",
        ("Only when a thread needs you", "Seulement quand un fil a besoin de vous"),
        ("Approvals, questions and failures. Finished turns stay quiet.", "Autorisations, questions et échecs. Les tours terminés restent silencieux.");
    APP_BATTERY = General, "app-battery",
        ("Battery optimization", "Optimisation de la batterie"),
        ("Many phones stop apps that stay in the background, to save battery. An exemption keeps RustyCrew connected.", "Beaucoup de téléphones arrêtent les applications restées en arrière-plan pour économiser la batterie. Une exemption garde RustyCrew connecté.");
    APP_WATCHED = General, "app-watched",
        ("Machines", "Machines"),
        ("", "");
    APP_LOCK = General, "app-lock",
        ("App lock", "Verrouillage de l’application"),
        ("Ask for the fingerprint, the face or the PIN of this phone when RustyCrew opens, and after a minute away from it. Notifications then leave out the command that an agent wants to run.", "Demander l’empreinte, le visage ou le code de ce téléphone à l’ouverture de RustyCrew, et après une minute d’absence. Les notifications n’affichent alors plus la commande qu’un agent veut lancer.");
    APP_VERSION = General, "app-version",
        ("Version of the app", "Version de l’application"),
        ("The button asks GitHub for a newer one. Nothing is asked before you press it, and nothing is installed before you agree.", "Le bouton demande à GitHub s’il en existe une plus récente. Rien n’est demandé avant que vous appuyiez, et rien n’est installé sans votre accord.");

    IOS_NOTICES = General, "ios-notices",
        ("Notifications on iPhone and iPad", "Notifications sur iPhone et iPad"),
        ("This app shows news of your threads only while it is open. Apple passes notifications on to a closed app only if its maker has a paid developer account, which RustyCrew does not have.", "Cette application ne donne des nouvelles de vos fils que lorsqu’elle est ouverte. Apple ne transmet des notifications à une application fermée que si son éditeur a un compte développeur payant, ce que RustyCrew n’a pas.");
    IOS_LOCK = General, "ios-lock",
        ("App lock", "Verrouillage de l’application"),
        ("Ask for Face ID, Touch ID or the passcode of this device when RustyCrew opens, and after a minute away from it.", "Demander Face ID, Touch ID ou le code de cet appareil à l’ouverture de RustyCrew, et après une minute d’absence.");
    IOS_VERSION = General, "ios-version",
        ("Version of the app", "Version de l’application"),
        ("On iPhone and iPad it does not update itself: build a newer one and install it over this one.", "Sur iPhone et iPad elle ne se met pas à jour seule : compilez une version plus récente et installez-la par-dessus.");

    MODE = Appearance, "mode",
        ("Color scheme", "Mode de couleur"),
        ("", "");
    THEMES = Appearance, "themes",
        ("Themes", "Thèmes"),
        ("Pick a palette for light mode and one for dark mode.", "Choisissez une palette pour le mode clair et une pour le mode sombre.");
    CONTRAST = Appearance, "contrast",
        ("Contrast", "Contraste"),
        ("Adjust the contrast of colors and borders across the interface.", "Ajuste le contraste des couleurs et des bordures de toute l’interface.");
    SHARED_PANEL = Appearance, "shared-panel",
        ("Shared panel width", "Largeur de panneau commune"),
        ("Use one right panel width in every thread. When off, each thread keeps its own width.", "Une seule largeur du panneau de droite pour tous les fils. Désactivé, chaque fil garde la sienne.");
    CHAT_WIDTH = Appearance, "chat-width",
        ("Chat width", "Largeur de la conversation"),
        ("Set how wide messages and the composer can grow on large screens.", "Largeur maximale des messages et de la zone de saisie sur les grands écrans.");
    EFFORT_DISPLAY = Appearance, "effort-display",
        ("Effort display", "Affichage de l’effort"),
        ("Show reasoning effort in the composer as its name, such as High, or as bars.", "Montre l’effort de raisonnement dans la zone de saisie par son nom, par exemple High, ou par des barres.");
    MOTION = Appearance, "motion",
        ("Motion", "Animations"),
        ("How much panels, menus and messages move. Reduced only lets them fade. It is off while your system asks for less movement.", "Ampleur des mouvements des panneaux, menus et messages. Réduites ne garde que les fondus. Elles sont coupées tant que votre système demande moins de mouvement.");
    COMPOSER_CONTEXT = Appearance, "composer-context",
        ("Composer context", "Contexte sous la saisie"),
        ("Keep branch and worktree controls below the composer after a thread starts.", "Garde les commandes de branche et de worktree sous la zone de saisie après le début d’un fil.");
    INTERFACE_SIZE = Appearance, "interface-size",
        ("Interface text size", "Taille du texte de l’interface"),
        ("Scales the whole interface.", "Met toute l’interface à l’échelle.");
    PROMPT_SIZE = Appearance, "prompt-size",
        ("Message text size", "Taille du texte des messages"),
        ("The size of messages and of what you type in the composer.", "La taille des messages et de ce que vous tapez.");
    CODE_SIZE = Appearance, "code-size",
        ("Code text size", "Taille du texte du code"),
        ("Code blocks, diffs and files.", "Blocs de code, diffs et fichiers.");
    TERMINAL_SIZE = Appearance, "terminal-size",
        ("Terminal text size", "Taille du texte du terminal"),
        ("", "");
    INTERFACE_FONT = Appearance, "interface-font",
        ("Interface font", "Police de l’interface"),
        ("Put before the default fonts. Use the name of a font installed on this device.", "Placée avant les polices par défaut. Indiquez le nom d’une police installée sur cet appareil.");
    PROMPT_FONT = Appearance, "prompt-font",
        ("Prompt font", "Police des prompts"),
        ("For messages and the composer. Empty follows the interface font.", "Pour les messages et la saisie. Vide, elle suit la police de l’interface.");
    CODE_FONT = Appearance, "code-font",
        ("Code font", "Police du code"),
        ("For code, diffs and files.", "Pour le code, les diffs et les fichiers.");
    TERMINAL_FONT = Appearance, "terminal-font",
        ("Terminal font", "Police du terminal"),
        ("Empty follows the code font.", "Vide, elle suit la police du code.");
    FONT_SMOOTHING = Appearance, "font-smoothing",
        ("Font smoothing", "Lissage des polices"),
        ("Render text with crisper edges. Turn it off if text looks thin.", "Dessine le texte avec des bords plus nets. Désactivez-le si le texte paraît fin.");
    WRAP_CODE = Appearance, "wrap-code",
        ("Word wrap", "Retour à la ligne"),
        ("Wrap long lines of code instead of scrolling sideways.", "Replie les longues lignes de code au lieu de défiler sur le côté.");

    CHECK_UPDATES = About, "check-updates",
        ("Look for new versions", "Chercher les nouvelles versions"),
        ("The server asks GitHub when it starts, then once a day, whether a newer RustyCrew is out. Nothing is sent about you and nothing is installed.", "Le serveur demande à GitHub à son démarrage, puis une fois par jour, si un RustyCrew plus récent est sorti. Rien sur vous n’est envoyé et rien n’est installé.");

    SEND_KEY = Chat, "send-key",
        ("Send shortcut", "Raccourci d’envoi"),
        ("Choose when Enter sends a prompt or inserts a new line.", "Choisissez quand Entrée envoie un prompt ou insère une ligne.");
    FOLLOW_UP = Chat, "follow-up",
        ("Follow-up behavior", "Messages de suivi"),
        ("Queue follow-ups while the agent runs or steer the current run. Press Alt+Enter to do the opposite for one message.", "Met les suivis en file pendant que l’agent travaille, ou réoriente le travail en cours. Alt+Entrée fait l’inverse pour un message.");
    TOOL_CALLS = Chat, "tool-calls",
        ("Tool calls in chat", "Appels d’outils dans la conversation"),
        ("Choose which tool calls the conversation shows.", "Choisissez les appels d’outils que la conversation affiche.");
    OPEN_AT_LAST = Chat, "open-at-last",
        ("Open threads at your last message", "Ouvrir les fils à votre dernier message"),
        ("Start at the message you sent last instead of the end of the thread.", "Commencer au dernier message que vous avez envoyé plutôt qu’à la fin du fil.");
    RESIZE_IMAGES = Chat, "resize-images",
        ("Resize image attachments", "Redimensionner les images jointes"),
        ("Shrink large images before they are sent, to spare tokens.", "Réduit les grandes images avant l’envoi, pour économiser des tokens.");
    DEFAULT_EDITOR = Chat, "default-editor",
        ("Open file links in", "Ouvrir les liens de fichiers dans"),
        ("The editor that \"Open in\" uses.", "L’éditeur utilisé par « Ouvrir dans ».");

    DIFF_LAYOUT = Diffs, "diff-layout",
        ("Diff layout", "Disposition des diffs"),
        ("Show changes in one column or side by side.", "Affiche les changements sur une colonne ou côte à côte.");
    DIFF_COLORS = Diffs, "diff-colors",
        ("Diff colors", "Couleurs des diffs"),
        ("Blue and orange stay readable with red-green color blindness.", "Le bleu et l’orange restent lisibles avec un daltonisme rouge-vert.");
    DIFF_WHITESPACE = Diffs, "diff-whitespace",
        ("Hide whitespace changes", "Masquer les changements d’espaces"),
        ("Leave out lines that only differ in spaces and tabs.", "Ignore les lignes qui ne diffèrent que par des espaces et des tabulations.");
    DIFF_COLLAPSED = Diffs, "diff-collapsed",
        ("Collapse files by default", "Replier les fichiers par défaut"),
        ("Open the changes with every file folded.", "Ouvre les changements avec tous les fichiers repliés.");
    PROACTIVE_PANELS = Diffs, "proactive-panels",
        ("Open changes panels proactively", "Ouvrir les panneaux de changements d’office"),
        ("Open the changes or the pull request when a turn made some.", "Ouvre les changements ou la pull request quand un tour en a produit.");

    MCP_SERVERS = Tools, "mcp-servers",
        ("MCP servers", "Serveurs MCP"),
        ("Programs and sites that give agents more tools. RustyCrew passes them to each agent when it starts, from the next message on, and leaves the agents’ own files alone.", "Programmes et sites qui donnent plus d’outils aux agents. RustyCrew les passe à chaque agent à son démarrage, dès le prochain message, sans toucher aux fichiers des agents.");
    TOOLS_OF_AGENT = Tools, "tools-of-agent",
        ("Provider and project", "Fournisseur et projet"),
        ("Shows the MCP servers and skills that this provider has there. One that you turn off is left out of the threads of RustyCrew, and stays on in your terminal.", "Montre les serveurs MCP et les compétences que ce fournisseur y trouve. Ce que vous désactivez n’est plus donné aux fils de RustyCrew, et reste actif dans votre terminal.");

    AUTO_SETTLE = Threads, "auto-settle",
        ("Settle idle threads after", "Classer les fils inactifs après"),
        ("A settled thread leaves the list of active threads and comes back with its next message. 0 turns it off.", "Un fil classé quitte la liste des fils actifs et revient à son prochain message. 0 désactive.");
    SETTLE_ON_MERGE = Threads, "settle-on-merge",
        ("Settle when the pull request ends", "Classer à la fin de la pull request"),
        ("Settle a thread when its pull request is merged or closed.", "Classe un fil quand sa pull request est fusionnée ou fermée.");
    SNOOZE_OPTIONS = Threads, "snooze-options",
        ("Snooze options", "Options de pause"),
        ("The choices of every snooze menu, listed soonest first. A weekday means the next one after today.", "Les choix de tous les menus de pause, du plus proche au plus lointain. Un jour de la semaine désigne le prochain après aujourd’hui.");
    AUTO_RESUME = Threads, "auto-resume",
        ("Resume when the usage limit resets", "Reprendre quand la limite d’utilisation est levée"),
        ("A thread stopped by the usage limit goes on by itself once the limit is over. It never uses a reset or extra credit.", "Un fil arrêté par la limite d’utilisation reprend seul une fois la limite passée. Il n’utilise jamais de réinitialisation ni de crédit en plus.");
    RESUME_AFTER_RESTART = Threads, "resume-after-restart",
        ("Resume after a restart", "Reprendre après un redémarrage"),
        ("Threads that were still working when RustyCrew closed go on by themselves once it starts again, one after the other. Threads you stopped stay stopped.", "Les fils qui travaillaient encore à la fermeture de RustyCrew reprennent seuls à son redémarrage, l’un après l’autre. Les fils que vous avez arrêtés le restent.");
    NEW_CONFIG = Threads, "new-config",
        ("Agent, model and permissions", "Agent, modèle et autorisations"),
        ("Used when you start a thread. You can change them for each thread.", "Utilisés au démarrage d’un fil. Vous pouvez les changer pour chaque fil.");
    NEW_WORKSPACE = Threads, "new-workspace",
        ("Where threads work", "Où travaillent les fils"),
        ("A worktree gives the thread its own branch and folder, so threads do not step on each other.", "Un worktree donne au fil sa propre branche et son propre dossier, pour que les fils ne se marchent pas dessus.");

    GIT_INSTRUCTIONS = SourceControl, "commit-instructions",
        ("Commit and pull request instructions", "Consignes pour les commits et pull requests"),
        ("Added to what the agent is told when it writes a commit message or a pull request.", "Ajoutées à ce que l’agent reçoit quand il rédige un message de commit ou une pull request.");
    GIT_WRITER = SourceControl, "writer",
        ("Who writes them", "Qui les rédige"),
        ("An agent names new threads and drafts commit messages and pull requests. Without one, Claude Code names its threads with Haiku, other threads keep their first words, and messages come from the file names.", "Un agent nomme les nouveaux fils et prépare les messages de commit et les pull requests. Sans lui, Claude Code nomme ses fils avec Haiku, les autres gardent leurs premiers mots, et les messages viennent des noms de fichiers.");
    WATCH_PULL_REQUESTS = SourceControl, "watch-pull-requests",
        ("Wake agents for their pull request", "Réveiller les agents pour leur pull request"),
        ("The agent of a thread gets a message when its pull request needs work. Each such turn uses your agent's limits. A thread can choose otherwise in its Pull request tab, and threads started by an agent are left out.", "L’agent d’un fil reçoit un message quand sa pull request demande du travail. Chaque tour lancé ainsi consomme les limites de votre agent. Un fil peut choisir autrement dans son onglet Pull request, et les fils lancés par un agent sont laissés de côté.");
    WAKE_ON_CHECKS = SourceControl, "wake-on-checks",
        ("Wake on failed checks", "Réveiller quand une vérification échoue"),
        ("Applies to the threads that are woken for their pull request. Pull requests of outsiders are left out.", "S’applique aux fils réveillés pour leur pull request. Les pull requests de personnes extérieures sont laissées de côté.");
    WAKE_ON_REVIEWS = SourceControl, "wake-on-reviews",
        ("Wake on reviews and comments", "Réveiller pour les relectures et commentaires"),
        ("From owners, members and collaborators of the repository, and from the bots you name below. What the GitHub account of the server writes does not count.", "Ceux des propriétaires, membres et collaborateurs du dépôt, et des robots que vous nommez ci-dessous. Ce qu’écrit le compte GitHub du serveur ne compte pas.");
    WAKE_BOTS = SourceControl, "wake-bots",
        ("Bots that may wake an agent", "Robots qui peuvent réveiller un agent"),
        ("Names of their GitHub accounts, with commas between them. Their reviews are then read by your agents, except on pull requests where an outsider or another bot wrote. Empty ignores all bots.", "Noms de leurs comptes GitHub, séparés par des virgules. Vos agents lisent alors leurs relectures, sauf sur les pull requests où une personne extérieure ou un autre robot a écrit. Vide : tous les robots sont ignorés.");
    GIT_BRANCH_PREFIX = Worktrees, "branch-prefix",
        ("Branch prefix", "Préfixe des branches"),
        ("Put before the name of the branches that threads create.", "Placé devant le nom des branches créées par les fils.");
    GIT_WORKTREE_ROOT = Worktrees, "worktree-root",
        ("Worktree folder", "Dossier des worktrees"),
        ("Where worktrees go. Empty uses the RustyCrew data folder.", "Où vont les worktrees. Vide, le dossier de données de RustyCrew est utilisé.");

    CONNECT = Access, "connect",
        ("Connect server", "Serveur Connect"),
        ("Lists this machine on a Connect server, where you sign in from any device.", "Inscrit cette machine sur un serveur Connect, où vous vous connectez depuis n’importe quel appareil.");
    CONNECT_BROWSERS = Access, "connect-browsers",
        ("Browsers through Connect", "Navigateurs via Connect"),
        ("A browser runs the pages that your Connect server sends it, so whoever controls that server could change them. The app does not depend on it.", "Un navigateur exécute les pages que votre serveur Connect lui envoie : qui contrôle ce serveur pourrait les modifier. L’application n’en dépend pas.");
}

/// Rows that only the Android app has.
const OF_APP: [&Entry; 3] = [&APP_NOTICES, &APP_LOCK, &APP_VERSION];
/// Rows that only the app for iPhone and iPad has.
const OF_IOS: [&Entry; 3] = [&IOS_NOTICES, &IOS_LOCK, &IOS_VERSION];
/// Rows that the app has only after a choice in another one.
const HIDDEN_ROWS: [&Entry; 4] = [
    &APP_NOTICES_BLOCKED,
    &APP_NOTICES_WAITING,
    &APP_BATTERY,
    &APP_WATCHED,
];
/// Rows about what a browser does and the app does itself.
const OF_BROWSER: [&Entry; 2] = [&NOTIFICATIONS, &NOTIFY_WAITING];

/// Rows that match `query`, the best first: a title that starts with the words, then any
/// title, then a description or the name of the page. Every word must be found.
pub fn search(query: &str, in_app: bool) -> Vec<&'static Entry> {
    let system = crate::phone::get().map(|phone| phone.system);
    find(query, in_app.then(|| system.unwrap_or_default()))
}

/// `around` is the system of the app around the page, `None` in a browser.
fn find(query: &str, around: Option<System>) -> Vec<&'static Entry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, &'static Entry)> = ALL
        .iter()
        .filter(|entry| {
            let others = match around {
                None => [&OF_APP[..], &OF_IOS],
                Some(System::Android) => [&OF_BROWSER[..], &OF_IOS],
                Some(System::Ios) => [&OF_BROWSER[..], &OF_APP],
            };
            !others.iter().any(|rows| rows.contains(entry)) && !HIDDEN_ROWS.contains(entry)
        })
        .filter_map(|entry| {
            let title = entry.title.get().to_lowercase();
            let rest = format!("{} {}", entry.hint.get(), entry.section.label()).to_lowercase();
            let all = |text: &str| words.iter().all(|word| text.contains(word.as_str()));
            let rank = if title.starts_with(words[0].as_str()) && all(&title) {
                0
            } else if all(&title) {
                1
            } else if all(&format!("{title} {rest}")) {
                2
            } else {
                return None;
            };
            Some((rank, *entry))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn anchors_are_unique_and_titles_not_empty() {
        let mut seen = HashSet::new();
        for entry in ALL {
            assert!(seen.insert(entry.id), "{} is used twice", entry.id);
            assert!(
                !entry.title.en.is_empty() && !entry.title.fr.is_empty() && !entry.id.contains(' ')
            );
        }
    }

    #[test]
    fn no_text_names_the_upstream_product() {
        // But for the row that imports from it.
        for entry in ALL.iter().filter(|entry| entry.id != IMPORT_T3.id) {
            for text in [entry.title.en, entry.title.fr, entry.hint.en, entry.hint.fr] {
                assert!(!text.contains("T3"), "{text}");
            }
        }
    }

    #[test]
    fn an_empty_search_finds_nothing() {
        assert!(search("", false).is_empty());
        assert!(search("   ", false).is_empty());
    }

    #[test]
    fn titles_rank_before_descriptions() {
        let found = search("confirmation", false);
        assert!(found.len() >= 4);
        assert!(
            found
                .iter()
                .take(4)
                .all(|e| e.title.en.contains("confirmation"))
        );
        let found = search("pull request", false);
        let first_title = found
            .iter()
            .position(|e| !e.title.en.to_lowercase().contains("pull request"));
        let last_title = found
            .iter()
            .rposition(|e| e.title.en.to_lowercase().contains("pull request"));
        if let (Some(first), Some(last)) = (first_title, last_title) {
            assert!(last < first, "titles come first");
        }
    }

    #[test]
    fn the_switches_of_the_machine_are_found() {
        let first = |words| search(words, false).first().map(|e| e.id);
        assert_eq!(first("computer awake"), Some("keep-awake"));
        assert_eq!(first("new versions"), Some("check-updates"));
    }

    #[test]
    fn every_word_must_match_and_case_does_not_matter() {
        assert_eq!(
            search("SHELL terminals", false).first().map(|e| e.id),
            Some("shell")
        );
        assert!(search("shell zzzz", false).is_empty());
        assert!(search("é", false).is_empty());
    }

    #[test]
    fn rows_of_the_app_are_found_only_there() {
        let has = |in_app| search("app lock", in_app).contains(&&APP_LOCK);
        assert!(has(true) && !has(false));
        // Each has its own notifications.
        let first = |in_app| search("notifications", in_app)[0].id;
        assert_eq!(
            (first(true), first(false)),
            ("app-notices", "notifications")
        );
    }

    #[test]
    fn each_system_has_its_own_rows() {
        let has = |around, entry: &Entry| {
            let found = find(entry.title.get(), around);
            found.iter().any(|row| row.id == entry.id)
        };
        let systems = [None, Some(System::Android), Some(System::Ios)];
        for row in OF_APP {
            assert_eq!(systems.map(|around| has(around, row)), [false, true, false]);
        }
        for row in OF_IOS {
            assert_eq!(systems.map(|around| has(around, row)), [false, false, true]);
        }
        for row in OF_BROWSER {
            assert_eq!(systems.map(|around| has(around, row)), [true, false, false]);
        }
    }

    #[test]
    fn the_page_name_finds_its_rows() {
        let found = search("worktrees", false);
        assert!(found.iter().any(|e| e.section == Section::Worktrees));
        let diffs = search("diff", false);
        assert!(diffs.iter().any(|e| e.id == "diff-layout"));
    }
}
