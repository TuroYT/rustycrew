//! `SkillsList`: the skills an agent can use in a project, read from the folders where each
//! agent keeps them. Only the head of each `SKILL.md` is read, and nothing is written.

use super::{Reply, paths, workspace};
use crate::api::existing_project;
use crate::{
    Shared, catalog,
    util::{first_chars, internal},
};
use rustycrew_agents::{Launch, history::Source};
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::{AgentId, Driver, Skill, SkillSource, rpc::SkillsList};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Skills read from one folder.
const MAX_PER_FOLDER: usize = 500;
/// Read from a `SKILL.md`: the head holds its front matter.
const HEAD_BYTES: u64 = 16 * 1024;
const MAX_NAME_CHARS: usize = 100;
const MAX_DESCRIPTION_CHARS: usize = 400;

/// Which agent's folders a configured agent reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Claude,
    Codex,
    OpenCode,
    Gemini,
    Copilot,
}

impl Family {
    fn of(id: &str, driver: Driver) -> Option<Self> {
        match (id, driver) {
            ("claude", _) | (_, Driver::Claude) => Some(Self::Claude),
            ("codex", _) | (_, Driver::Codex) => Some(Self::Codex),
            ("opencode", _) => Some(Self::OpenCode),
            ("gemini", _) => Some(Self::Gemini),
            ("copilot", _) => Some(Self::Copilot),
            _ => None,
        }
    }

    /// Folders in the order that decides which skill wins when two share a name. `account` is
    /// the folder of a Claude Code or Codex account, which may not be the usual one.
    fn folders(
        self,
        home: &Path,
        account: Option<&Path>,
        project: Option<&Path>,
    ) -> Vec<(PathBuf, SkillSource)> {
        let (own, shared): (&[&str], &[&str]) = match self {
            Self::Claude => (&[".claude/skills"], &[]),
            Self::Codex => (&[".codex/skills"], &[".agents/skills"]),
            Self::OpenCode => (
                &[".opencode/skill", ".opencode/skills"],
                &[".claude/skills"],
            ),
            Self::Gemini => (&[".gemini/skills"], &[".agents/skills"]),
            // Its folders differ between a project and the home: `.github` is project only.
            Self::Copilot => (&[], &[".claude/skills", ".agents/skills"]),
        };
        let mut folders = Vec::new();
        if let Some(project) = project {
            if self == Self::Copilot {
                folders.push((project.join(".github/skills"), SkillSource::Project));
            }
            let all = own.iter().chain(shared);
            folders.extend(all.map(|relative| (project.join(relative), SkillSource::Project)));
        }
        if self == Self::Copilot {
            for relative in [".copilot/skills", ".agents/skills"] {
                folders.push((home.join(relative), SkillSource::Personal));
            }
            return folders;
        }
        match account {
            Some(account) => folders.push((account.join("skills"), SkillSource::Personal)),
            None => folders.extend(
                own.iter()
                    .map(|relative| (home.join(relative), SkillSource::Personal)),
            ),
        }
        for relative in shared {
            folders.push((home.join(relative), SkillSource::Personal));
        }
        if self == Self::OpenCode {
            folders.push((home.join(".config/opencode/skill"), SkillSource::Personal));
            folders.push((home.join(".config/opencode/skills"), SkillSource::Personal));
        }
        if self == Self::Codex {
            let account = account.map_or_else(|| home.join(".codex"), Path::to_owned);
            folders.push((account.join("skills/.system"), SkillSource::System));
        }
        folders
    }
}

pub async fn list(app: &Shared, call: SkillsList) -> Reply<Vec<Skill>> {
    let project = existing_project(app, &call.project_id).await?;
    let root = workspace::canonical_folder(&project.path).await?;
    let home = paths::home()?;
    let settings = app.store.settings().await.map_err(internal)?;
    let mut agents = catalog::described(&settings);
    agents.retain(|(id, _)| call.agent.as_ref().is_none_or(|wanted| wanted == id));
    tokio::task::spawn_blocking(move || {
        let mut found = Vec::new();
        for (agent, launch) in agents {
            let off = settings
                .agents
                .get(&agent)
                .map_or(&[][..], |entry| &entry.skills_off);
            found.extend(in_use(&agent, &launch, off, &home, &root));
        }
        found
    })
    .await
    .map_err(internal)
}

/// The skills that the agent uses, without those that it starts without.
fn in_use(
    agent: &AgentId,
    launch: &Launch,
    off: &[String],
    home: &Path,
    project: &Path,
) -> Vec<Skill> {
    let mut skills = of_entry(agent, launch, home, Some(project));
    skills.retain(|skill| !key(launch.driver, skill).is_some_and(|key| off.contains(&key)));
    skills
}

/// How the agent calls a skill when it is told to start without it. `None` when it cannot be told.
pub(super) fn key(driver: Driver, skill: &Skill) -> Option<String> {
    match driver {
        Driver::Codex => Some(skill.name.clone()),
        // By its folder, whatever the file says.
        Driver::Claude => {
            let folder = Path::new(skill.path.as_deref()?).parent()?;
            Some(folder.file_name()?.to_str()?.to_owned())
        }
        Driver::Acp | Driver::Unknown => None,
    }
}

/// The skills of an entry of the settings, from the folder of its own account.
pub(super) fn of_entry(
    agent: &AgentId,
    launch: &Launch,
    home: &Path,
    project: Option<&Path>,
) -> Vec<Skill> {
    let Some(family) = Family::of(agent.as_str(), launch.driver) else {
        return Vec::new();
    };
    let account = Source::of(launch);
    let account = account.as_ref().map(Source::root);
    for_agent(agent, family, home, account, project)
}

fn for_agent(
    agent: &AgentId,
    family: Family,
    home: &Path,
    account: Option<&Path>,
    project: Option<&Path>,
) -> Vec<Skill> {
    let mut seen = HashSet::new();
    let mut skills = Vec::new();
    for (folder, source) in family.folders(home, account, project) {
        let inside = project.filter(|_| source == SkillSource::Project);
        for mut skill in scan(&folder, source, inside) {
            if seen.insert(skill.name.to_lowercase()) {
                skill.agent = agent.clone();
                skills.push(skill);
            }
        }
    }
    skills
}

/// The skills in the sub folders of `folder`, by name. With `inside`, a skill that is a link
/// to somewhere outside that folder is left out: a project must not point at other files.
fn scan(folder: &Path, source: SkillSource, inside: Option<&Path>) -> Vec<Skill> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut dirs: Vec<_> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    let mut skills = Vec::new();
    for dir in dirs.into_iter().take(MAX_PER_FOLDER) {
        let file = dir.join("SKILL.md");
        let Ok(real) = canonicalize(&file) else {
            continue;
        };
        if inside.is_some_and(|root| !real.starts_with(root)) {
            continue;
        }
        let Some(head) = read_head(&real) else {
            continue;
        };
        let fallback = dir.file_name().map(|name| name.to_string_lossy());
        let (name, description) = front_matter(&head);
        let Some(name) = name.or_else(|| fallback.map(|name| name.into_owned())) else {
            continue;
        };
        skills.push(Skill {
            name: first_chars(&name, MAX_NAME_CHARS).to_owned(),
            description: first_chars(&description.unwrap_or_default(), MAX_DESCRIPTION_CHARS)
                .to_owned(),
            source,
            path: file.to_str().map(str::to_owned),
            agent: AgentId::new(""),
        });
    }
    skills
}

fn read_head(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(HEAD_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// `name` and `description` of the block between the first two `---` lines. Block scalars
/// (`>`, `|`) and indented continuation lines are joined with spaces.
fn front_matter(text: &str) -> (Option<String>, Option<String>) {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return (None, None);
    }
    let (mut name, mut description) = (None, None);
    let mut current: Option<(&str, String)> = None;
    let mut store = |entry: Option<(&str, String)>| {
        if let Some((key, value)) = entry {
            let value = value.trim().to_owned();
            match key {
                "name" if !value.is_empty() => name = Some(value),
                "description" if !value.is_empty() => description = Some(value),
                _ => {}
            }
        }
    };
    for line in lines {
        if line.trim_end() == "---" {
            break;
        }
        let indented = line.starts_with([' ', '\t']);
        if indented || line.trim().is_empty() {
            if let Some((_, value)) = current.as_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
            continue;
        }
        store(current.take());
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim();
            let value = match value {
                ">" | "|" | ">-" | "|-" | ">+" | "|+" => "",
                value => unquote(value),
            };
            current = Some((key.trim(), value.to_owned()));
        }
    }
    store(current);
    let tidy = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
    (name.map(tidy), description.map(tidy))
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_platform::testing::link_folder;

    fn skill(dir: &Path, folder: &str, text: &str) {
        let at = dir.join(folder);
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("SKILL.md"), text).unwrap();
    }

    #[test]
    fn front_matter_reads_plain_quoted_and_folded_values() {
        let text = "---\nname: review\ndescription: \"Reviews a diff\"\n---\n# Body\n";
        assert_eq!(
            front_matter(text),
            (Some("review".into()), Some("Reviews a diff".into()))
        );
        let folded = "---\nname: 'x'\ndescription: >\n  First line\n  second line\nother: 1\n---\n";
        assert_eq!(
            front_matter(folded),
            (Some("x".into()), Some("First line second line".into()))
        );
        let long = "---\ndescription: one\n  two\n---\n";
        assert_eq!(front_matter(long), (None, Some("one two".into())));
    }

    #[test]
    fn a_file_without_front_matter_or_with_an_open_block_gives_what_it_can() {
        assert_eq!(front_matter(""), (None, None));
        assert_eq!(front_matter("# Title only\n"), (None, None));
        assert_eq!(front_matter("---\nname: a\n"), (Some("a".into()), None));
        assert_eq!(
            front_matter("\u{feff}---\nname: b\n---\n").0,
            Some("b".into())
        );
        assert_eq!(front_matter("---\n---\n"), (None, None));
        assert_eq!(front_matter("---\nname:\n---\n"), (None, None));
    }

    #[test]
    fn skills_come_from_folders_named_by_their_directory_when_unnamed() {
        let dir = tempfile::tempdir().unwrap();
        skill(
            dir.path(),
            "b-skill",
            "---\nname: Beta\ndescription: Second\n---\n",
        );
        skill(dir.path(), "a-skill", "no front matter");
        skill(dir.path(), ".hidden", "---\nname: no\n---\n");
        std::fs::create_dir_all(dir.path().join("empty")).unwrap();
        let found = scan(dir.path(), SkillSource::Personal, None);
        let names: Vec<_> = found.iter().map(|skill| skill.name.as_str()).collect();
        assert_eq!(names, ["a-skill", "Beta"]);
        assert_eq!(found[1].description, "Second");
        assert!(Path::new(found[1].path.as_deref().unwrap()).ends_with("b-skill/SKILL.md"));
        assert!(scan(&dir.path().join("missing"), SkillSource::Personal, None).is_empty());
    }

    #[test]
    fn a_long_name_and_description_are_cut_on_characters() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "---\nname: {}\ndescription: {}\n---\n",
            "é".repeat(150),
            "ü".repeat(900)
        );
        skill(dir.path(), "long", &text);
        let found = scan(dir.path(), SkillSource::Personal, None);
        assert_eq!(found[0].name.chars().count(), MAX_NAME_CHARS);
        assert_eq!(found[0].description.chars().count(), MAX_DESCRIPTION_CHARS);
    }

    #[test]
    fn a_project_cannot_point_a_skill_outside_itself() {
        let dir = tempfile::tempdir().unwrap();
        let (project, outside) = (dir.path().join("project"), dir.path().join("outside"));
        let skills = project.join(".claude/skills");
        std::fs::create_dir_all(&skills).unwrap();
        skill(&skills, "mine", "---\nname: mine\n---\n");
        skill(
            &outside,
            "secret",
            "---\nname: secret\ndescription: leaked\n---\n",
        );
        link_folder(&outside.join("secret"), &skills.join("link"));
        let project = canonicalize(&project).unwrap();
        let found = scan(&skills, SkillSource::Project, Some(&project));
        let names: Vec<_> = found.iter().map(|skill| skill.name.as_str()).collect();
        assert_eq!(names, ["mine"]);
        // A personal folder may hold links: that is how people share skills between agents.
        let personal = scan(&skills, SkillSource::Personal, None);
        assert_eq!(personal.len(), 2);
    }

    #[test]
    fn the_project_wins_over_the_user_and_each_agent_has_its_own_list() {
        let dir = tempfile::tempdir().unwrap();
        let (home, project) = (dir.path().join("home"), dir.path().join("project"));
        skill(
            &project.join(".claude/skills"),
            "deploy",
            "---\nname: deploy\ndescription: project\n---\n",
        );
        skill(
            &home.join(".claude/skills"),
            "deploy",
            "---\nname: Deploy\ndescription: personal\n---\n",
        );
        skill(
            &home.join(".claude/skills"),
            "notes",
            "---\nname: notes\n---\n",
        );
        skill(
            &home.join(".codex/skills/.system"),
            "plan",
            "---\nname: plan\n---\n",
        );
        let project = canonicalize(&project).unwrap();
        let claude = for_agent(
            &"claude".into(),
            Family::Claude,
            &home,
            None,
            Some(&project),
        );
        let seen: Vec<_> = claude
            .iter()
            .map(|skill| (skill.name.as_str(), skill.source, skill.agent.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                ("deploy", SkillSource::Project, "claude"),
                ("notes", SkillSource::Personal, "claude")
            ]
        );
        let codex = for_agent(&"codex".into(), Family::Codex, &home, None, Some(&project));
        assert_eq!(codex.len(), 1);
        assert_eq!(codex[0].source, SkillSource::System);
    }

    #[test]
    fn a_second_account_has_the_skills_of_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        let named = |name: &str| format!("---\nname: {name}\n---\n");
        skill(&path("home/.claude/skills"), "first", &named("first"));
        skill(&path("work/skills"), "second", &named("second"));
        skill(&path("work/skills/.system"), "shipped", &named("shipped"));
        std::fs::create_dir_all(path("project")).unwrap();
        let project = canonicalize(path("project")).unwrap();
        let names = |driver, variable: &str| {
            let work = path("work").to_str().unwrap().to_owned();
            let launch = Launch {
                driver,
                command: "agent".into(),
                args: Vec::new(),
                env: [(variable.to_owned(), work)].into(),
            };
            let found = of_entry(&"work".into(), &launch, &path("home"), Some(&project));
            let names: Vec<_> = found.into_iter().map(|skill| skill.name).collect();
            names
        };
        assert_eq!(names(Driver::Claude, "CLAUDE_CONFIG_DIR"), ["second"]);
        assert_eq!(names(Driver::Codex, "CODEX_HOME"), ["second", "shipped"]);
        assert!(names(Driver::Acp, "CODEX_HOME").is_empty());
    }

    #[test]
    fn copilot_reads_its_own_folders_and_the_shared_ones() {
        let dir = tempfile::tempdir().unwrap();
        let (home, project) = (dir.path().join("home"), dir.path().join("project"));
        skill(&project.join(".github/skills"), "a", "---\nname: a\n---\n");
        skill(&home.join(".copilot/skills"), "b", "---\nname: b\n---\n");
        skill(&home.join(".agents/skills"), "c", "---\nname: c\n---\n");
        skill(&home.join(".claude/skills"), "d", "---\nname: d\n---\n");
        let project = canonicalize(&project).unwrap();
        let found = for_agent(
            &"copilot".into(),
            Family::Copilot,
            &home,
            None,
            Some(&project),
        );
        let names: Vec<_> = found.iter().map(|skill| skill.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c"]);
        assert_eq!(Family::of("copilot", Driver::Acp), Some(Family::Copilot));
    }

    #[test]
    fn agents_without_a_known_folder_have_no_skills() {
        assert_eq!(Family::of("claude", Driver::Acp), Some(Family::Claude));
        assert_eq!(Family::of("mine", Driver::Claude), Some(Family::Claude));
        assert_eq!(Family::of("gemini", Driver::Acp), Some(Family::Gemini));
        assert_eq!(Family::of("custom", Driver::Acp), None);
    }
}
