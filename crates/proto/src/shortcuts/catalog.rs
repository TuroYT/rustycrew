//! Every command there is, with its default shortcuts.

use rustycrew_i18n::{Text, text};

/// A command. Its effect is given by the component that has it on screen, through
/// `Commands::on`.
#[derive(Debug)]
pub struct Spec {
    /// What the rules in `Settings::keybinding_rules` name.
    pub id: &'static str,
    pub group: Text,
    pub title: Text,
    /// Keys and where they apply, see `When`. The first that the browser lets through is the
    /// one shown on screen.
    pub keys: &'static [(&'static str, &'static str)],
}

const fn spec(
    id: &'static str,
    group: Text,
    title: Text,
    keys: &'static [(&'static str, &'static str)],
) -> Spec {
    Spec {
        id,
        group,
        title,
        keys,
    }
}

/// What has the focus in these two gets the keys first.
const PAGE: &str = "!terminalFocus && !browserFocus";
const TERMINAL: &str = "terminalFocus";

const GENERAL: Text = text!("General", "Général");
const LAYOUT: Text = text!("Layout", "Disposition");
const PROJECT: Text = text!("Project", "Projet");
const TERMINAL_GROUP: Text = text!("Terminal", "Terminal");
const THREADS: Text = text!("Threads", "Fils");
const THIS_THREAD: Text = text!("This thread", "Ce fil");
const MESSAGE: Text = text!("Message", "Message");
const USAGE: Text = text!("Usage", "Utilisation");

/// Browsers keep Ctrl+N, Ctrl+T, Ctrl+W and Ctrl+1 to 9 for themselves unless the client runs
/// as an app of its own, hence a second shortcut with Alt for those.
pub const CATALOG: &[Spec] = &[
    spec(
        "palette.open",
        GENERAL,
        text!("Open the command palette", "Ouvrir la palette de commandes"),
        &[("mod+k", "")],
    ),
    spec(
        "settings.open",
        GENERAL,
        text!("Open settings", "Ouvrir les réglages"),
        &[("mod+,", PAGE)],
    ),
    spec(
        "usage.open",
        GENERAL,
        text!("Open usage", "Ouvrir l’utilisation"),
        &[("mod+u", PAGE)],
    ),
    spec(
        "schedules.open",
        GENERAL,
        text!("Open scheduled tasks", "Ouvrir les tâches planifiées"),
        &[],
    ),
    spec(
        "pull_requests.open",
        GENERAL,
        text!("Open pull requests", "Ouvrir les pull requests"),
        &[],
    ),
    spec(
        "theme.choose",
        GENERAL,
        text!("Choose a theme", "Choisir un thème"),
        &[("mod+alt+a", PAGE)],
    ),
    spec(
        "theme.next",
        GENERAL,
        text!(
            "Switch between light, dark and system theme",
            "Passer du thème clair au sombre ou au système"
        ),
        &[("mod+alt+shift+a", PAGE)],
    ),
    spec(
        "modal.close",
        GENERAL,
        text!(
            "Close settings or usage",
            "Fermer les réglages ou l’utilisation"
        ),
        &[("escape", "modalOpen && !editableFocus")],
    ),
    spec(
        "sidebar.toggle",
        LAYOUT,
        text!(
            "Show or hide the sidebar",
            "Afficher ou masquer la barre latérale"
        ),
        &[(
            "mod+b",
            "!terminalFocus && !browserFocus && !composerSelection",
        )],
    ),
    spec(
        "sidebar.filter",
        LAYOUT,
        text!("Search in the sidebar", "Chercher dans la barre latérale"),
        &[],
    ),
    spec(
        "area.next",
        LAYOUT,
        text!("Go to the next area", "Aller à la zone suivante"),
        &[("f6", "")],
    ),
    spec(
        "area.previous",
        LAYOUT,
        text!("Go to the previous area", "Aller à la zone précédente"),
        &[("shift+f6", "")],
    ),
    spec(
        "nav.back",
        LAYOUT,
        text!("Go back", "Revenir en arrière"),
        &[("mod+[", PAGE)],
    ),
    spec(
        "nav.forward",
        LAYOUT,
        text!("Go forward", "Avancer"),
        &[("mod+]", PAGE)],
    ),
    spec(
        "panel.toggle",
        LAYOUT,
        text!(
            "Show or hide the right panel",
            "Afficher ou masquer le panneau de droite"
        ),
        &[("mod+alt+b", "")],
    ),
    spec(
        "panel.maximize",
        LAYOUT,
        text!(
            "Maximize the right panel, or restore it",
            "Agrandir le panneau de droite, ou le restaurer"
        ),
        &[("mod+alt+e", "rightPanelOpen")],
    ),
    spec(
        "panel.new",
        LAYOUT,
        text!(
            "Open something in the right panel",
            "Ouvrir quelque chose dans le panneau de droite"
        ),
        &[
            ("mod+t", "rightPanelOpen && !terminalFocus"),
            ("alt+t", "rightPanelOpen && !terminalFocus"),
        ],
    ),
    spec(
        "panel.close",
        LAYOUT,
        text!(
            "Close the tab of the right panel",
            "Fermer l’onglet du panneau de droite"
        ),
        &[
            ("mod+w", "rightPanelOpen && !terminalFocus"),
            ("alt+x", "rightPanelOpen && !terminalFocus"),
        ],
    ),
    spec(
        "panel.reopen",
        LAYOUT,
        text!(
            "Reopen the last closed tab",
            "Rouvrir le dernier onglet fermé"
        ),
        &[
            ("mod+shift+t", "rightPanelOpen && !terminalFocus"),
            ("alt+shift+t", "rightPanelOpen && !terminalFocus"),
        ],
    ),
    spec(
        "panel.diff",
        LAYOUT,
        text!(
            "Show or hide changes",
            "Afficher ou masquer les changements"
        ),
        &[("mod+d", PAGE)],
    ),
    spec(
        "panel.files",
        LAYOUT,
        text!("Show or hide files", "Afficher ou masquer les fichiers"),
        &[],
    ),
    spec(
        "panel.crew",
        LAYOUT,
        text!("Show or hide the crew", "Afficher ou masquer le Crew"),
        &[],
    ),
    spec(
        "details.toggle",
        LAYOUT,
        text!(
            "Show or hide the thread details",
            "Afficher ou masquer les détails du fil"
        ),
        &[(
            "mod+shift+b",
            "threadOpen && !terminalFocus && !browserFocus",
        )],
    ),
    spec(
        "files.go",
        PROJECT,
        text!("Go to a file", "Aller à un fichier"),
        &[("mod+p", PAGE)],
    ),
    spec(
        "project.search",
        PROJECT,
        text!(
            "Search in the project's files",
            "Chercher dans les fichiers du projet"
        ),
        &[("mod+shift+f", PAGE)],
    ),
    spec(
        "project.add",
        PROJECT,
        text!("Add a project", "Ajouter un projet"),
        &[],
    ),
    spec(
        "sessions.import",
        PROJECT,
        text!("Import Claude sessions", "Importer des sessions Claude"),
        &[],
    ),
    spec(
        "drawer.toggle",
        TERMINAL_GROUP,
        text!(
            "Show or hide the terminal",
            "Afficher ou masquer le terminal"
        ),
        &[("mod+j", "")],
    ),
    spec(
        "terminal.new",
        TERMINAL_GROUP,
        text!("Open a new terminal", "Ouvrir un nouveau terminal"),
        &[("mod+n", TERMINAL), ("alt+n", TERMINAL)],
    ),
    spec(
        "terminal.split",
        TERMINAL_GROUP,
        text!(
            "Split the terminal side by side",
            "Diviser le terminal côte à côte"
        ),
        &[("mod+d", TERMINAL)],
    ),
    spec(
        "terminal.split_vertical",
        TERMINAL_GROUP,
        text!(
            "Split the terminal top and bottom",
            "Diviser le terminal en haut et en bas"
        ),
        &[("mod+shift+d", TERMINAL)],
    ),
    spec(
        "terminal.close",
        TERMINAL_GROUP,
        text!("Close the terminal", "Fermer le terminal"),
        &[("mod+w", TERMINAL), ("alt+x", TERMINAL)],
    ),
    spec(
        "terminal.next",
        TERMINAL_GROUP,
        text!("Next terminal", "Terminal suivant"),
        &[("ctrl+alt+]", TERMINAL)],
    ),
    spec(
        "terminal.previous",
        TERMINAL_GROUP,
        text!("Previous terminal", "Terminal précédent"),
        &[("ctrl+alt+[", TERMINAL)],
    ),
    spec(
        "thread.new",
        THREADS,
        text!("New thread", "Nouveau fil"),
        &[("mod+n", PAGE), ("alt+n", PAGE), ("mod+shift+o", PAGE)],
    ),
    spec(
        "thread.new_here",
        THREADS,
        text!("New thread in this project", "Nouveau fil dans ce projet"),
        &[("mod+shift+n", PAGE), ("alt+shift+n", PAGE)],
    ),
    spec(
        "thread.new_without_project",
        THREADS,
        text!("New thread without a project", "Nouveau fil sans projet"),
        &[("mod+alt+n", PAGE)],
    ),
    spec(
        "thread.next",
        THREADS,
        text!("Next thread", "Fil suivant"),
        &[("mod+shift+]", PAGE), ("alt+arrowdown", PAGE)],
    ),
    spec(
        "thread.previous",
        THREADS,
        text!("Previous thread", "Fil précédent"),
        &[
            ("mod+shift+[", PAGE),
            (
                "alt+arrowup",
                "!terminalFocus && !browserFocus && !(composerFocus && composerEmpty)",
            ),
        ],
    ),
    spec(
        "thread.waiting",
        THREADS,
        text!(
            "Go to the thread that has waited longest",
            "Aller au fil qui attend depuis le plus longtemps"
        ),
        &[("alt+w", PAGE)],
    ),
    spec(
        "thread.jump.1",
        THREADS,
        text!("Go to thread 1", "Aller au fil 1"),
        &[
            (
                "mod+1",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+1",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.2",
        THREADS,
        text!("Go to thread 2", "Aller au fil 2"),
        &[
            (
                "mod+2",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+2",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.3",
        THREADS,
        text!("Go to thread 3", "Aller au fil 3"),
        &[
            (
                "mod+3",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+3",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.4",
        THREADS,
        text!("Go to thread 4", "Aller au fil 4"),
        &[
            (
                "mod+4",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+4",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.5",
        THREADS,
        text!("Go to thread 5", "Aller au fil 5"),
        &[
            (
                "mod+5",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+5",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.6",
        THREADS,
        text!("Go to thread 6", "Aller au fil 6"),
        &[
            (
                "mod+6",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+6",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.7",
        THREADS,
        text!("Go to thread 7", "Aller au fil 7"),
        &[
            (
                "mod+7",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+7",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.8",
        THREADS,
        text!("Go to thread 8", "Aller au fil 8"),
        &[
            (
                "mod+8",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+8",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.jump.9",
        THREADS,
        text!("Go to thread 9", "Aller au fil 9"),
        &[
            (
                "mod+9",
                "!terminalFocus && !browserFocus && !modelPickerOpen",
            ),
            (
                "alt+9",
                "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen",
            ),
        ],
    ),
    spec(
        "thread.undo",
        THREADS,
        text!(
            "Undo the last change to a thread",
            "Annuler le dernier changement d’un fil"
        ),
        &[("mod+z", "!editableFocus && !terminalFocus && !browserFocus")],
    ),
    spec(
        "thread.stop",
        THIS_THREAD,
        text!("Stop the turn", "Arrêter le tour"),
        &[(
            "escape",
            "!modalOpen && !terminalFocus && !browserFocus && (!editableFocus || composerFocus && composerEmpty)",
        )],
    ),
    spec(
        "thread.find",
        THIS_THREAD,
        text!("Find in the conversation", "Chercher dans la conversation"),
        &[("mod+f", "!terminalFocus && !browserFocus && !findFocus")],
    ),
    spec(
        "thread.settle",
        THIS_THREAD,
        text!("Settle or reopen", "Classer ou rouvrir"),
        &[("mod+shift+s", PAGE)],
    ),
    spec(
        "thread.pin",
        THIS_THREAD,
        text!("Pin or unpin", "Épingler ou désépingler"),
        &[("mod+shift+p", PAGE)],
    ),
    spec(
        "thread.rename",
        THIS_THREAD,
        text!("Rename", "Renommer"),
        &[("f2", PAGE)],
    ),
    spec(
        "thread.archive",
        THIS_THREAD,
        text!("Archive", "Archiver"),
        &[],
    ),
    spec(
        "thread.delete",
        THIS_THREAD,
        text!("Delete", "Supprimer"),
        &[],
    ),
    spec(
        "thread.copy_link",
        THIS_THREAD,
        text!("Copy the link to the thread", "Copier le lien du fil"),
        &[("mod+shift+c", PAGE)],
    ),
    spec(
        "thread.copy_pr",
        THIS_THREAD,
        text!(
            "Copy the number of the pull request",
            "Copier le numéro de la pull request"
        ),
        &[("mod+shift+k", PAGE)],
    ),
    spec(
        "thread.open_editor",
        THIS_THREAD,
        text!(
            "Open the folder in your editor",
            "Ouvrir le dossier dans votre éditeur"
        ),
        &[("mod+o", PAGE)],
    ),
    spec(
        "composer.focus",
        MESSAGE,
        text!("Write a message", "Écrire un message"),
        &[("mod+i", "!browserFocus")],
    ),
    spec(
        "composer.model",
        MESSAGE,
        text!("Choose the model", "Choisir le modèle"),
        &[("mod+shift+m", PAGE)],
    ),
    spec(
        "composer.effort",
        MESSAGE,
        text!(
            "Choose the reasoning effort",
            "Choisir l’effort de réflexion"
        ),
        &[("mod+shift+e", PAGE)],
    ),
    spec(
        "composer.effort_lower",
        MESSAGE,
        text!(
            "Lower the reasoning effort",
            "Baisser l’effort de réflexion"
        ),
        &[("ctrl+shift+,", PAGE)],
    ),
    spec(
        "composer.effort_raise",
        MESSAGE,
        text!(
            "Raise the reasoning effort",
            "Augmenter l’effort de réflexion"
        ),
        &[("ctrl+shift+.", PAGE)],
    ),
    spec(
        "composer.permissions",
        MESSAGE,
        text!(
            "Choose the permission mode",
            "Choisir le mode d’autorisation"
        ),
        &[("mod+shift+a", PAGE)],
    ),
    spec(
        "composer.plan",
        MESSAGE,
        text!("Plan first, or not", "Planifier d’abord, ou non"),
        &[("alt+p", PAGE)],
    ),
    spec(
        "composer.workspace",
        MESSAGE,
        text!(
            "Choose where the thread works",
            "Choisir où travaille le fil"
        ),
        &[("mod+shift+x", PAGE)],
    ),
    spec(
        "composer.branch",
        MESSAGE,
        text!("Choose the branch", "Choisir la branche"),
        &[("mod+shift+g", PAGE)],
    ),
    spec(
        "composer.previous_worktree",
        MESSAGE,
        text!(
            "Use the previous worktree again",
            "Reprendre le worktree précédent"
        ),
        &[("mod+shift+l", PAGE)],
    ),
    spec(
        "composer.attach",
        MESSAGE,
        text!("Attach files", "Joindre des fichiers"),
        &[],
    ),
    spec(
        "composer.dictate",
        MESSAGE,
        text!("Dictate, or stop dictating", "Dicter, ou arrêter de dicter"),
        &[("mod+alt+m", PAGE)],
    ),
    spec(
        "composer.stash",
        MESSAGE,
        text!(
            "Put the message aside, or take it back",
            "Mettre le message de côté, ou le reprendre"
        ),
        &[("mod+s", PAGE)],
    ),
    spec(
        "composer.send_and_next",
        MESSAGE,
        text!(
            "Send and go to the next thread",
            "Envoyer et passer au fil suivant"
        ),
        &[("mod+enter", "composerFocus && threadOpen && !turnRunning")],
    ),
    spec(
        "composer.send_other",
        MESSAGE,
        text!(
            "Send the other way: queue instead of steer, or the reverse",
            "Envoyer autrement : file d’attente au lieu de réorienter, ou l’inverse"
        ),
        &[("mod+enter", "composerFocus && threadOpen && turnRunning")],
    ),
    spec(
        "composer.send_background",
        MESSAGE,
        text!(
            "Start the thread and stay here",
            "Démarrer le fil et rester ici"
        ),
        &[(
            "mod+enter",
            "composerFocus && draftThreadRoute && !threadOpen",
        )],
    ),
    spec(
        "composer.send_and_new",
        MESSAGE,
        text!(
            "Start the thread and write another one",
            "Démarrer le fil et en écrire un autre"
        ),
        &[("mod+alt+enter", "composerFocus && draftThreadRoute")],
    ),
    spec(
        "queue.steer",
        MESSAGE,
        text!(
            "Send the first queued message now",
            "Envoyer maintenant le premier message en attente"
        ),
        &[(
            "mod+shift+enter",
            "threadOpen && !terminalFocus && !browserFocus",
        )],
    ),
    spec(
        "queue.edit",
        MESSAGE,
        text!(
            "Edit the last queued message",
            "Modifier le dernier message en attente"
        ),
        &[("alt+arrowup", "composerFocus && composerEmpty")],
    ),
    spec(
        "usage.cost",
        USAGE,
        text!("Show the cost", "Afficher le coût"),
        &[("c", "usagePageOpen && !editableFocus")],
    ),
    spec(
        "usage.tokens",
        USAGE,
        text!("Show the tokens", "Afficher les tokens"),
        &[("t", "usagePageOpen && !editableFocus")],
    ),
    spec(
        "usage.limits",
        USAGE,
        text!("Show the limits", "Afficher les limites"),
        &[("l", "usagePageOpen && !editableFocus")],
    ),
    spec(
        "usage.day",
        USAGE,
        text!("Show the past day", "Afficher le dernier jour"),
        &[("mod+shift+1", "usagePageOpen")],
    ),
    spec(
        "usage.week",
        USAGE,
        text!("Show 7 days", "Afficher 7 jours"),
        &[("mod+shift+2", "usagePageOpen")],
    ),
    spec(
        "usage.month",
        USAGE,
        text!("Show 30 days", "Afficher 30 jours"),
        &[
            ("mod+shift+3", "usagePageOpen && !isMac"),
            // macOS takes Cmd+Shift+3 for screenshots.
            ("mod+alt+3", "usagePageOpen && isMac"),
        ],
    ),
    spec(
        "usage.quarter",
        USAGE,
        text!("Show 90 days", "Afficher 90 jours"),
        &[
            ("mod+shift+4", "usagePageOpen && !isMac"),
            // macOS takes Cmd+Shift+4 for screenshots.
            ("mod+alt+4", "usagePageOpen && isMac"),
        ],
    ),
];
