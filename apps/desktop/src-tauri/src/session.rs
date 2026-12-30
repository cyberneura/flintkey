//! App state that does not depend on the window. Reads the config folder, finds installed apps, searches, and
//! plans runs.

use flintkey_core::apps::{self, InstalledApp};
use flintkey_core::builtin;
use flintkey_core::calc;
use flintkey_core::icon::{self, ICONS_FILE, IconConfig, IconSource};
use flintkey_core::launch::{self, Machine, Plan, Process};
use flintkey_core::search::Searcher;
use flintkey_core::send::{self, Handover, SendTo};
use flintkey_core::settings::Settings;
use flintkey_core::store::{LoadedCommands, Store, StoredCommand};
use flintkey_core::usage::{USAGE_FILE, Usage};
use flintkey_core::{Action, Os, Output, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long the apps read from the Windows shell are used before it is asked again. It takes half a second, and the
/// files are read each time the launcher is shown or one of them changes.
const SHELL_APPS_KEPT: Duration = Duration::from_secs(60);
const SETTINGS_FILE: &str = "settings.yaml";
/// The id of an installed app found by [`apps::scan`] or [`apps::from_shell`]. No command file can have it: `:` is not in file names
/// Flintkey writes, and the folder is read on macOS, where Finder shows `:` as `/`.
const APP_ID_PREFIX: &str = "app:";

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub keywords: Vec<String>,
    pub hotkey: Option<String>,
    /// `url` / `app` / `script` / `terminal`, `calc` for the calculator's answer, `flintkey` for a command of
    /// Flintkey itself, or `send` for a destination of `send_to`.
    pub kind: &'static str,
    /// One line describing what happens (URL, app name, command).
    pub detail: String,
    /// The pictures to show, best first: the command's own icon, the site's favicon or the app's icon, then the
    /// icon of its tag. The page shows the first one that loads, or the icon of `kind` if none does.
    pub icons: Vec<IconRef>,
    /// Values typed after the keyword, in order.
    pub params: Vec<RowParam>,
    /// Whether the command has `help` or `help_run`.
    pub help: bool,
    /// Whether the settings window can open it: it comes from a command file whose name `Store` accepts.
    pub editable: bool,
    /// Set for an installed app found on this machine, which has no command file.
    pub app: Option<RowApp>,
    /// Whether it is a command file's URL, which can be copied ([`Session::url`]).
    pub url: bool,
}

/// What the menu of an app's row needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RowApp {
    /// Where the app is. `None` when Windows only gives an id for it.
    pub path: Option<String>,
}

/// What a new command that opens an app starts with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewApp {
    pub title: String,
    /// The `app` value: the app's name when that finds the same app, or else its path.
    pub app: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RowParam {
    pub name: String,
    pub required: bool,
}

/// What showing a command's help takes. Built by [`Session::help`].
pub struct HelpJob {
    pub text: Option<String>,
    pub output: HelpOutput,
}

pub enum HelpOutput {
    None,
    /// `help_run` already ran since the files were last read.
    Known(Result<String, String>),
    /// Run this, then hand the result to [`Session::remember_help`] with `reading`.
    Run {
        process: Process,
        reading: u64,
    },
}

/// One picture a row can show. The page passes it back to the `icon` command to get the image.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum IconRef {
    /// The icon of an app bundle, drawn by the system.
    App {
        path: String,
    },
    File {
        path: String,
    },
    Url {
        url: String,
    },
    /// The icon of the site of a page.
    Favicon {
        url: String,
    },
}

impl From<IconSource> for IconRef {
    fn from(source: IconSource) -> Self {
        match source {
            IconSource::File(path) => IconRef::File {
                path: path.display().to_string(),
            },
            IconSource::Url(url) => IconRef::Url { url },
        }
    }
}

pub struct Session {
    store: Store,
    usage_path: PathBuf,
    home: PathBuf,
    os: Os,
    settings: Settings,
    settings_problems: Vec<String>,
    commands: Vec<StoredCommand>,
    /// How many command files were read, usable or not, whether or not this machine lists them.
    command_files: usize,
    command_problems: Vec<String>,
    /// What [`params::warnings`] says about the command files, by file. They still load.
    command_warnings: Vec<String>,
    icon_config: IconConfig,
    icon_problems: Vec<String>,
    app_source: AppSource,
    apps: Vec<InstalledApp>,
    /// When `apps` was last read from the Windows shell.
    shell_apps_read: Option<Instant>,
    /// Built-in commands: Flintkey's own (`flintkey_core::builtin`), then those for the OS
    /// (`flintkey_core::system`).
    system: Vec<StoredCommand>,
    /// `commands`, then the built-in commands, then the installed apps no command already opens. What is searched
    /// and run.
    entries: Vec<StoredCommand>,
    /// The icons of each of `entries`, best first.
    entry_icons: Vec<Vec<IconRef>>,
    /// The number of the last reading started, and of the last one applied. Readings run on other threads and can
    /// finish out of order; one started before the applied one read older files and is dropped.
    readings_started: u64,
    reading_applied: u64,
    usage: Usage,
    searcher: Searcher,
    /// The output of `help_run` by command id, for the files as last read.
    help_outputs: HashMap<String, Result<String, String>>,
}

/// Where installed apps are looked for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AppSource {
    Folders(Vec<PathBuf>),
    /// The Apps folder of the Windows shell.
    Shell,
}

impl AppSource {
    /// `None` if the shell does not answer.
    fn read(&self) -> Option<Vec<InstalledApp>> {
        match self {
            AppSource::Folders(folders) => Some(apps::scan(folders)),
            #[cfg(windows)]
            AppSource::Shell => crate::shell_apps::items().map(apps::from_shell),
            #[cfg(not(windows))]
            AppSource::Shell => None,
        }
    }
}

/// Reads the commands, usage counts and apps from disk. Built by [`Session::reading`].
pub struct Reading {
    number: u64,
    store: Store,
    usage_path: PathBuf,
    /// `None` keeps the apps the session has.
    app_source: Option<AppSource>,
}

/// What [`Reading::read`] found, for [`Session::apply`].
pub struct Read {
    number: u64,
    icons: std::io::Result<Result<IconConfig, Vec<flintkey_core::Diagnostic>>>,
    commands: std::io::Result<LoadedCommands>,
    usage: Usage,
    /// `None` keeps the apps the session has.
    apps: Option<Vec<InstalledApp>>,
}

impl Reading {
    /// On macOS apps are found by their file name; the folders are read, not Spotlight.
    pub fn read(&self) -> Read {
        Read {
            number: self.number,
            icons: self.store.load_icons(),
            commands: self.store.load_commands(),
            usage: Usage::load(&self.usage_path),
            apps: self.app_source.as_ref().and_then(AppSource::read),
        }
    }
}

impl Session {
    pub fn new(config_dir: PathBuf, state_dir: &Path, home: PathBuf, os: Os) -> Self {
        let app_source = match os {
            Os::Macos => AppSource::Folders(apps::folders(&home)),
            Os::Windows => AppSource::Shell,
            Os::Linux => AppSource::Folders(Vec::new()),
        };
        let mut system = builtin::commands();
        system.extend(match os {
            Os::Macos => flintkey_core::system::macos_commands(Path::exists),
            Os::Windows => flintkey_core::system::windows_commands(),
            Os::Linux => Vec::new(),
        });
        Self {
            store: Store::new(config_dir),
            usage_path: state_dir.join(USAGE_FILE),
            home,
            os,
            settings: Settings::default(),
            settings_problems: Vec::new(),
            commands: Vec::new(),
            command_files: 0,
            command_problems: Vec::new(),
            command_warnings: Vec::new(),
            icon_config: IconConfig::default(),
            icon_problems: Vec::new(),
            app_source,
            apps: Vec::new(),
            shell_apps_read: None,
            system,
            entries: Vec::new(),
            entry_icons: Vec::new(),
            readings_started: 0,
            reading_applied: 0,
            usage: Usage::default(),
            searcher: Searcher::default(),
            help_outputs: HashMap::new(),
        }
    }

    /// Searches `folders` for apps instead of where the system keeps them. With none, nothing is read.
    pub fn with_app_folders(mut self, folders: Vec<PathBuf>) -> Self {
        self.app_source = AppSource::Folders(folders);
        self
    }

    /// Leaves out the built-in commands, so only the command files and the apps are left.
    pub fn without_system(mut self) -> Self {
        self.system.clear();
        self
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn os(&self) -> Os {
        self.os
    }

    pub fn config_dir(&self) -> &Path {
        self.store.root()
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Reloads `settings.yaml`. If it cannot be read, keeps the last good settings
    /// (if a typo reset the hotkey to the default, the user would lose the way to fix it).
    pub fn reload_settings(&mut self) {
        self.settings_problems.clear();
        match self.store.load_settings() {
            Ok(Ok(settings)) => self.settings = settings,
            Ok(Err(problems)) => {
                self.settings_problems
                    .extend(problems.iter().map(|problem| format!("{SETTINGS_FILE}: {problem}")));
            }
            Err(error) => self.settings_problems.push(format!("{SETTINGS_FILE}: {error}")),
        }
    }

    /// Reads `commands/*.yaml`, the usage counts and the installed apps again, holding the session the whole time.
    /// The app uses [`Session::reading`] instead, so the session is not locked while the disk is read. Apps from the
    /// Windows shell are read only that way: waiting for them here would hold up the main thread.
    pub fn reload(&mut self) {
        let mut reading = self.reading();
        reading.app_source.take_if(|source| *source == AppSource::Shell);
        self.apply(reading.read());
    }

    /// What [`Session::reload`] reads, detached from the session so it can be read without holding its lock.
    pub fn reading(&mut self) -> Reading {
        self.readings_started += 1;
        let shell_is_recent = self.app_source == AppSource::Shell
            && self
                .shell_apps_read
                .is_some_and(|when| when.elapsed() < SHELL_APPS_KEPT);
        Reading {
            number: self.readings_started,
            store: Store::new(self.store.root().to_path_buf()),
            usage_path: self.usage_path.clone(),
            app_source: (!shell_is_recent).then(|| self.app_source.clone()),
        }
    }

    /// Takes in what [`Reading::read`] read, unless a reading started later has been applied already. Returns
    /// whether it was applied.
    pub fn apply(&mut self, read: Read) -> bool {
        if read.number < self.reading_applied {
            return false;
        }
        self.reading_applied = read.number;
        // The command or a script its help runs may have changed.
        self.help_outputs.clear();
        self.command_problems.clear();
        self.command_warnings.clear();
        self.icon_problems.clear();
        // A broken icons.yaml only costs the icons it defines, so it is not worth keeping the last good one.
        self.icon_config = match read.icons {
            Ok(Ok(config)) => config,
            Ok(Err(problems)) => {
                self.icon_problems
                    .extend(problems.iter().map(|problem| format!("{ICONS_FILE}: {problem}")));
                IconConfig::default()
            }
            Err(error) => {
                self.icon_problems.push(format!("{ICONS_FILE}: {error}"));
                IconConfig::default()
            }
        };
        self.usage = read.usage;
        if let Some(apps) = read.apps {
            self.apps = apps;
            self.shell_apps_read = Some(Instant::now());
        }
        match read.commands {
            Ok(loaded) => {
                self.command_files = loaded.commands.len() + loaded.broken.len();
                // Every valid file, whether or not this machine lists it: a warning is about what the file says.
                self.command_warnings = loaded
                    .commands
                    .iter()
                    .flat_map(|stored| {
                        params::warnings(&stored.command)
                            .into_iter()
                            .map(move |warning| format!("commands/{}.yaml: {warning}", stored.id))
                    })
                    .collect();
                self.commands = loaded
                    .commands
                    .into_iter()
                    .filter(|stored| stored.command.enabled && stored.command.applies_to(self.os))
                    .collect();
                for broken in loaded.broken {
                    let name = broken
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    self.command_problems.extend(
                        broken
                            .problems
                            .iter()
                            .map(|problem| format!("commands/{name}: {problem}")),
                    );
                }
            }
            Err(error) => {
                self.command_files = 0;
                self.commands.clear();
                self.command_problems.push(format!("commands: {error}"));
            }
        }
        self.rebuild_entries();
        true
    }

    fn rebuild_entries(&mut self) {
        // An app that a command already opens as it is would be listed twice under the same name.
        let opened: Vec<&Path> = self
            .commands
            .iter()
            .chain(&self.system)
            .filter_map(|stored| match &stored.command.action {
                Action::App { app, args } if args.is_empty() => apps::find(&self.apps, app, &self.home),
                _ => None,
            })
            .map(|installed| installed.path.as_path())
            .collect();
        let found = self
            .apps
            .iter()
            .filter(|installed| !opened.contains(&installed.path.as_path()))
            .map(|installed| StoredCommand {
                id: format!("{APP_ID_PREFIX}{}", installed.path.display()),
                aliases: installed.aliases.clone(),
                command: flintkey_core::Command {
                    title: installed.name.clone(),
                    enabled: true,
                    keywords: Vec::new(),
                    params: Vec::new(),
                    help: None,
                    help_run: None,
                    hotkey: None,
                    pin: false,
                    icon: None,
                    tags: Vec::new(),
                    os: [].into(),
                    output: None,
                    action: Action::App {
                        app: installed.path.display().to_string(),
                        args: Vec::new(),
                    },
                },
            })
            .collect::<Vec<_>>();
        // A command file given a built-in command's id by hand (a file name with `:`) takes its place.
        let system = self
            .system
            .iter()
            .filter(|built_in| self.commands.iter().all(|stored| stored.id != built_in.id))
            .cloned()
            .map(|mut built_in| {
                // It hides the app it opens, which on Windows may have been the only entry in the user's language.
                if let Action::App { app, .. } = &built_in.command.action
                    && let Some(installed) = apps::find(&self.apps, app, &self.home)
                {
                    built_in.aliases.push(installed.name.clone());
                }
                built_in
            });
        self.entries = self.commands.iter().cloned().chain(system).chain(found).collect();
        let mut problems = Vec::new();
        self.entry_icons = self
            .entries
            .iter()
            .map(|stored| self.icons_of(stored, &mut problems))
            .collect();
        problems.dedup();
        self.icon_problems.extend(problems);
    }

    /// The pictures for `stored`, best first. An icon value that cannot be used is reported in `problems`.
    fn icons_of(&self, stored: &StoredCommand, problems: &mut Vec<String>) -> Vec<IconRef> {
        let command = &stored.command;
        let mut icons = Vec::new();
        let mut resolve =
            |value: &str, whose: String| match icon::resolve(value, &self.icon_config, self.store.root(), &self.home) {
                Ok(source) => Some(IconRef::from(source)),
                Err(problem) => {
                    problems.push(format!("{whose}: {problem}"));
                    None
                }
            };
        if let Some(own) = &command.icon {
            icons.extend(resolve(own, format!("commands/{}.yaml", stored.id)));
        }
        match &command.action {
            Action::Url { url } => match flintkey_core::system::settings_app(url) {
                Some(app) => icons.extend(apps::find(&self.apps, app, &self.home).map(|installed| IconRef::App {
                    path: installed.path.display().to_string(),
                })),
                // Only the site's root is ever requested for it (see `favicon::site_root`).
                None => icons.extend(flintkey_core::favicon::site_root(url).map(|root| IconRef::Favicon { url: root })),
            },
            Action::App { app, .. } => {
                icons.extend(apps::find(&self.apps, app, &self.home).map(|installed| IconRef::App {
                    path: installed.path.display().to_string(),
                }))
            }
            _ => {}
        }
        if let Some(tag_icon) = icon::tag_icon(&command.tags, &self.icon_config) {
            icons.extend(resolve(tag_icon, ICONS_FILE.to_string()));
        }
        icons
    }

    /// Problems in the config files. Settings first, then commands.
    pub fn problems(&self) -> Vec<String> {
        self.settings_problems
            .iter()
            .chain(&self.command_problems)
            .chain(&self.icon_problems)
            .cloned()
            .collect()
    }

    /// Things in the command files and in `send_to` that are allowed but likely a mistake (see
    /// [`params::warnings`]).
    pub fn warnings(&self) -> Vec<String> {
        let destinations = self.settings.send_to.iter().flat_map(|destination| {
            destination
                .warnings()
                .into_iter()
                .map(move |warning| format!("{SETTINGS_FILE}: `send_to` \"{}\": {warning}", destination.title))
        });
        self.command_warnings.iter().cloned().chain(destinations).collect()
    }

    /// Returns the commands, built-in commands and apps matching `query`, best match first. An empty query lists
    /// only the commands: hundreds of apps would bury them.
    ///
    /// When the query is a calculation ([`calc::evaluate`]), its answer comes first.
    pub fn search(&mut self, query: &str) -> Vec<Row> {
        let commands = self.commands.len();
        let empty = query.trim().is_empty();
        let mut rows: Vec<Row> = self
            .searcher
            .rank(&self.entries, &self.usage, query)
            .into_iter()
            .filter(|&index| !empty || index < commands)
            .map(|index| {
                let stored = &self.entries[index];
                let from_file = index < commands;
                let mut found = row(stored, &self.entry_icons[index], from_file);
                // A file named by hand with a character `Store` refuses (`:`) is read but cannot be opened there.
                found.editable = from_file && self.store.command_path(&stored.id).is_ok();
                found.url = from_file && matches!(stored.command.action, Action::Url { .. });
                found.app = (!from_file)
                    .then(|| self.installed(&stored.id))
                    .flatten()
                    .map(|installed| RowApp {
                        path: apps::file(&installed.path).map(|path| path.display().to_string()),
                    });
                found
            })
            .collect();
        if let Some(answer) = calc::evaluate(query).filter(|_| self.answers_calculations()) {
            // A keyword typed exactly keeps the first row, so Enter still runs that command.
            // Compared in lowercase, as the search does.
            let typed = query.trim().to_lowercase();
            let keyword_first = rows
                .first()
                .is_some_and(|first| first.keywords.iter().any(|keyword| keyword.to_lowercase() == typed));
            rows.insert(usize::from(keyword_first), calc_row(&answer));
        }
        // Nothing matches what is typed: offer where it can be sent instead.
        if rows.is_empty() && !empty {
            rows.extend(
                self.destinations()
                    .map(|(index, destination)| send_row(send::id(index, destination), destination)),
            );
        }
        rows
    }

    /// The destinations of `send_to` this OS has, with their position in the settings.
    pub fn destinations(&self) -> impl Iterator<Item = (usize, &SendTo)> {
        self.settings
            .send_to
            .iter()
            .enumerate()
            .filter(|(_, destination)| destination.applies_to(self.os))
    }

    /// What sending `typed` (the launcher's input) to the destination `id` names takes. `None` when `id` is not a
    /// destination's, including a command file that was given such an id by hand.
    pub fn handover(&self, id: &str, typed: &str, shell: Option<&str>) -> Option<Result<Handover, String>> {
        if self.commands.iter().any(|stored| stored.id == id) {
            return None;
        }
        Some(send::find(id, &self.settings.send_to)?.and_then(|destination| {
            if !destination.applies_to(self.os) {
                return Err(format!("\"{}\" is not available on this system", destination.title));
            }
            destination.handover(typed, params::Shell::of(self.os, shell))
        }))
    }

    /// The installed app whose row has the id `id`. `None` for every other row, including a command file that was given
    /// such an id by hand.
    fn installed(&self, id: &str) -> Option<&InstalledApp> {
        if self.commands.iter().any(|stored| stored.id == id) {
            return None;
        }
        let path = Path::new(id.strip_prefix(APP_ID_PREFIX)?);
        self.apps.iter().find(|installed| installed.path == path)
    }

    /// The file of the installed app `id`, to show in the file manager.
    pub fn app_file(&self, id: &str) -> Result<PathBuf, String> {
        let installed = self.installed(id).ok_or_else(|| format!("`{id}` no longer exists"))?;
        apps::file(&installed.path)
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("Windows does not say where {} is", installed.name))
    }

    /// What a new command that opens the installed app `id` starts with.
    pub fn new_app(&self, id: &str) -> Result<NewApp, String> {
        let installed = self.installed(id).ok_or_else(|| format!("`{id}` no longer exists"))?;
        // The name works on other machines too. Not when it means another app (two copies, or versions, of one).
        let by_name = apps::find(&self.apps, &installed.name, &self.home).is_some_and(|found| found == installed);
        Ok(NewApp {
            title: installed.name.clone(),
            app: if by_name {
                installed.name.clone()
            } else {
                flintkey_core::paths::collapse_home(&installed.path, &self.home)
            },
        })
    }

    /// The URL command `id` opens, with the values typed after its keyword in `typed` (the launcher's input).
    pub fn url(&self, id: &str, typed: &str) -> Result<String, String> {
        match self.bound(self.entry(id)?, typed, None)? {
            Action::Url { url } => Ok(url),
            _ => Err(format!("`{id}` opens no URL")),
        }
    }

    /// The action of `stored` with the values typed after its keyword in `typed`.
    fn bound(&self, stored: &StoredCommand, typed: &str, shell: Option<&str>) -> Result<Action, String> {
        let command = &stored.command;
        let values = params::after_keyword(&command.keywords, typed)
            .map(|rest| params::values(&command.params, rest))
            .unwrap_or_default();
        params::bind(
            &command.action,
            &command.params,
            &values,
            params::Shell::of(self.os, shell),
        )
    }

    /// The title of command `id`, and what is done with what it prints.
    pub fn output(&self, id: &str) -> Result<(String, Option<Output>), String> {
        let command = &self.entry(id)?.command;
        Ok((command.title.clone(), command.output))
    }

    /// The plan for something a destination launches (see [`Session::handover`]).
    pub fn plan_action(&self, action: &Action, shell: Option<&str>, path: Option<&str>) -> Result<Plan, String> {
        launch::plan(action, &self.machine(shell, path)).map_err(|error| error.to_string())
    }

    /// Whether the calculator's row can be shown and run: not when a command file was given its id by hand (a file
    /// name with `:` that Flintkey never writes). That command keeps the id, and the calculator steps aside.
    pub fn answers_calculations(&self) -> bool {
        self.entries.iter().all(|stored| stored.id != calc::ID)
    }

    /// How many files in `commands` were read as command files, including broken ones and those this machine does
    /// not list (disabled, or for another OS).
    pub fn command_files(&self) -> usize {
        self.command_files
    }

    /// (id, hotkey) of the commands that have a hotkey, in id order.
    pub fn hotkeys(&self) -> Vec<(String, String)> {
        self.commands
            .iter()
            .filter_map(|stored| Some((stored.id.clone(), stored.command.hotkey.clone()?)))
            .collect()
    }

    /// Plans how to run command `id` with the values typed after its keyword in `typed` (the launcher's input). Does
    /// not touch secrets.
    pub fn plan(&self, id: &str, typed: &str, shell: Option<&str>, path: Option<&str>) -> Result<Plan, String> {
        if self.own_request(id, typed).is_some() {
            return Err(format!("`{id}` is done by Flintkey itself; it launches nothing"));
        }
        let mut action = self.bound(self.entry(id)?, typed, shell)?;
        // Windows cannot start an app by the name the Start menu shows, which is how `find` may have known it (and
        // hidden the app's own row).
        if self.os == Os::Windows
            && let Action::App { app, args } = &mut action
            && args.is_empty()
            && let Some(installed) = apps::find(&self.apps, app, &self.home)
        {
            *app = installed.path.display().to_string();
        }
        launch::plan(&action, &self.machine(shell, path)).map_err(|error| error.to_string())
    }

    /// What command `id` asks Flintkey itself to do, when it is one of Flintkey's own built-in commands
    /// ([`builtin`]); `typed` is the launcher's input. `None` for every other command, including a command file that
    /// was given such an id by hand.
    pub fn own_request(&self, id: &str, typed: &str) -> Option<builtin::Request> {
        if self.commands.iter().any(|stored| stored.id == id) {
            return None;
        }
        builtin::request(id, typed)
    }

    /// The help of command `id`, and whether its `help_run` still has to run. `None` when it has no help.
    ///
    /// `help_run` runs with the command's `cwd` and its environment variables, except secret references: help runs
    /// as the user types, and must never ask to unlock 1Password.
    pub fn help(&self, id: &str, shell: Option<&str>, path: Option<&str>) -> Result<Option<HelpJob>, String> {
        let command = &self.entry(id)?.command;
        if command.help.is_none() && command.help_run.is_none() {
            return Ok(None);
        }
        let output = match (&command.help_run, self.help_outputs.get(id)) {
            (None, _) => HelpOutput::None,
            (Some(_), Some(known)) => HelpOutput::Known(known.clone()),
            (Some(run), None) => {
                let (cwd, env) = match &command.action {
                    Action::Script { cwd, env, .. } => (cwd.clone(), env.clone()),
                    Action::Terminal { cwd, .. } => (cwd.clone(), Default::default()),
                    _ => (None, Default::default()),
                };
                let env = env
                    .into_iter()
                    .filter(|(_, value)| !flintkey_core::secrets::is_reference(value))
                    .collect();
                let helper = Action::Script {
                    run: run.clone(),
                    // A `cwd` made from a parameter has no value yet.
                    cwd: cwd.filter(|cwd| {
                        !command
                            .params
                            .iter()
                            .any(|param| cwd.contains(&format!("{{{}}}", param.name)))
                    }),
                    env,
                };
                match launch::plan(&helper, &self.machine(shell, path)) {
                    Ok(Plan::Spawn(process)) => HelpOutput::Run {
                        process,
                        reading: self.reading_applied,
                    },
                    Ok(Plan::Open { .. }) => HelpOutput::None,
                    Err(error) => HelpOutput::Known(Err(error.to_string())),
                }
            }
        };
        Ok(Some(HelpJob {
            text: command.help.clone(),
            output,
        }))
    }

    /// Keeps the output of `help_run` of `id` until the files are read again. Dropped if they were read again while
    /// it ran (`reading` is what [`Session::help`] gave).
    pub fn remember_help(&mut self, id: &str, reading: u64, output: Result<String, String>) {
        if reading == self.reading_applied {
            self.help_outputs.insert(id.to_string(), output);
        }
    }

    fn entry(&self, id: &str) -> Result<&StoredCommand, String> {
        self.entries
            .iter()
            .find(|stored| stored.id == id)
            .ok_or_else(|| format!("`{id}` no longer exists"))
    }

    fn machine<'a>(&'a self, shell: Option<&'a str>, path: Option<&'a str>) -> Machine<'a> {
        Machine {
            os: self.os,
            home: &self.home,
            shell,
            path,
            terminal: self.settings.terminal,
        }
    }

    /// Records one use of `id`. Rereads the file before writing so counts written by other processes are not lost.
    pub fn record_use(&mut self, id: &str) -> std::io::Result<()> {
        self.usage = Usage::load(&self.usage_path);
        self.usage.record(id);
        self.usage.save(&self.usage_path)
    }
}

/// The row of the calculator's answer. Running it copies [`calc::Answer::text`].
fn calc_row(answer: &calc::Answer) -> Row {
    Row {
        id: calc::ID.to_string(),
        title: answer.shown(),
        keywords: Vec::new(),
        hotkey: None,
        kind: "calc",
        detail: format!("{} · Enter to copy", answer.expression),
        icons: Vec::new(),
        params: Vec::new(),
        help: false,
        editable: false,
        app: None,
        url: false,
    }
}

/// The row of a destination of `send_to`. A web address shows its site's icon.
fn send_row(id: String, destination: &SendTo) -> Row {
    let icons = match &destination.target {
        send::Target::Url(url) => flintkey_core::favicon::site_root(url)
            .map(|root| IconRef::Favicon { url: root })
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };
    Row {
        id,
        title: destination.title.clone(),
        keywords: Vec::new(),
        hotkey: None,
        kind: send::KIND,
        detail: destination.detail(),
        icons,
        params: Vec::new(),
        help: false,
        editable: false,
        app: None,
        url: false,
    }
}

/// `from_file`: the command comes from a command file, so it is not a built-in one whatever its id says.
fn row(stored: &StoredCommand, icons: &[IconRef], from_file: bool) -> Row {
    let command = &stored.command;
    let own = if from_file { None } else { builtin::detail(&stored.id) };
    let detail = match &command.action {
        _ if own.is_some() => own.unwrap_or_default().to_string(),
        Action::Url { url } => url.clone(),
        Action::App { app, args } => std::iter::once(app).chain(args).cloned().collect::<Vec<_>>().join(" "),
        Action::Script { run, .. } | Action::Terminal { run, .. } => run.lines().next().unwrap_or_default().to_string(),
    };
    Row {
        id: stored.id.clone(),
        title: command.title.clone(),
        keywords: command.keywords.clone(),
        hotkey: command.hotkey.clone(),
        kind: if own.is_some() {
            builtin::KIND
        } else {
            command.action.type_name()
        },
        detail,
        icons: icons.to_vec(),
        params: command
            .params
            .iter()
            .map(|param| RowParam {
                name: param.name.clone(),
                required: param.required,
            })
            .collect(),
        help: command.help.is_some() || command.help_run.is_some(),
        editable: false,
        app: None,
        url: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    struct Fixture {
        dir: TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            fs::create_dir_all(dir.path().join("config/commands")).unwrap();
            Self { dir }
        }

        fn command(&self, id: &str, source: &str) {
            fs::write(self.dir.path().join(format!("config/commands/{id}.yaml")), source).unwrap();
        }

        fn settings(&self, source: &str) {
            fs::write(self.dir.path().join("config/settings.yaml"), source).unwrap();
        }

        fn session(&self, os: Os) -> Session {
            Session::new(
                self.dir.path().join("config"),
                &self.dir.path().join("state"),
                PathBuf::from("/Users/me"),
                os,
            )
            .with_app_folders(Vec::new())
            .without_system()
        }
    }

    fn ids(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| row.id.as_str()).collect()
    }

    #[test]
    fn search_returns_rows_describing_each_action() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("site", "title: Site\nkeyword: s\ntype: url\nurl: https://example.com\n");
        fixture.command(
            "editor",
            "title: Editor\ntype: app\napp: Editor\nargs: [--new, ~/work]\n",
        );
        fixture.command(
            "deploy",
            "title: Deploy\ntype: script\nrun: |\n  fab deploy\n  echo done\n",
        );
        fixture.command("logs", "title: Logs\ntype: terminal\nrun: tail -f log\n");
        let mut session = fixture.session(Os::Macos);
        session.reload();

        // Act
        let rows = session.search("");

        // Assert
        let by_id = |id: &str| rows.iter().find(|row| row.id == id).unwrap().clone();
        assert_eq!(
            by_id("site"),
            Row {
                id: "site".into(),
                title: "Site".into(),
                keywords: vec!["s".into()],
                hotkey: None,
                kind: "url",
                detail: "https://example.com".into(),
                icons: vec![IconRef::Favicon {
                    url: "https://example.com/".into()
                }],
                params: vec![],
                help: false,
                editable: true,
                app: None,
                url: true,
            }
        );
        assert_eq!(
            (by_id("editor").kind, by_id("editor").detail),
            ("app", "Editor --new ~/work".into())
        );
        assert_eq!(
            (by_id("deploy").kind, by_id("deploy").detail),
            ("script", "fab deploy".into())
        );
        assert_eq!(
            (by_id("logs").kind, by_id("logs").detail),
            ("terminal", "tail -f log".into())
        );
    }

    #[test]
    fn a_calculation_is_answered_first_and_a_keyword_is_not_taken_over() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command(
            "site",
            "title: Site 2\nkeyword: s\ntype: url\nurl: https://example.com\n",
        );
        fixture.command(
            "double",
            "title: Double\nkeyword: 2*2\ntype: url\nurl: https://example.com\n",
        );
        fixture.command(
            "pair",
            "title: Pair\nkeyword: 33\ntype: url\nurl: https://example.com\n",
        );
        let mut session = fixture.session(Os::Macos);
        session.reload();

        // Act
        let calculated = session.search("1 + 2");
        let typed = session.search("s");
        let converted = session.search("10 in to cm");
        let keyword = session.search("2*2");
        let without_symbols = session.search("3*3");

        // Assert
        assert_eq!(calculated[0].id, calc::ID);
        assert_eq!(calculated[0].title, "3");
        assert_eq!(calculated[0].kind, "calc");
        assert!(!calculated[0].editable);
        assert_eq!(calculated[0].detail, "1 + 2 · Enter to copy");
        assert!(calculated[1..].iter().all(|row| row.id != calc::ID));
        assert_eq!(converted[0].id, calc::ID);
        assert_eq!(converted[0].title, "25.4 cm");
        assert_eq!(converted[0].detail, "10 in to cm · Enter to copy");
        assert_eq!(ids(&typed), vec!["site"]);
        // A keyword typed exactly stays first; the answer comes right after it.
        assert_eq!(ids(&keyword)[..2], ["double", calc::ID]);
        // A keyword that is the input only without its symbols is found, but the answer stays first.
        assert_eq!(ids(&without_symbols)[..2], [calc::ID, "pair"]);
    }

    // Windows does not allow `:` in a file name.
    #[cfg(unix)]
    #[test]
    fn a_command_file_with_the_calculators_id_keeps_it() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command(calc::ID, "title: Mine\ntype: url\nurl: https://example.com\n");
        let mut session = fixture.session(Os::Macos);
        session.reload();

        // Act
        let rows = session.search("1+1");

        // Assert
        assert!(!session.answers_calculations());
        assert!(rows.iter().all(|row| row.kind != "calc"));
    }

    /// A session whose app search looks in `Applications` inside the fixture, holding these bundles.
    fn with_apps(fixture: &Fixture, bundles: &[&str]) -> Session {
        let folder = fixture.dir.path().join("Applications");
        for bundle in bundles {
            fs::create_dir_all(folder.join(bundle).join("Contents")).unwrap();
        }
        let mut session = fixture.session(Os::Macos).with_app_folders(vec![folder]);
        session.reload();
        session
    }

    #[test]
    fn installed_apps_are_found_by_a_query_but_not_listed_without_one() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("site", "title: Site\ntype: url\nurl: https://example.com\n");
        let mut session = with_apps(&fixture, &["Calculator.app", "Calendar.app"]);
        let calculator = fixture
            .dir
            .path()
            .join("Applications")
            .join("Calculator.app")
            .display()
            .to_string();

        // Act
        let empty = session.search("");
        let found = session.search("calcu");

        // Assert
        assert_eq!(ids(&empty), ["site"]);
        assert_eq!(
            found,
            [Row {
                id: format!("app:{calculator}"),
                title: "Calculator".into(),
                keywords: vec![],
                hotkey: None,
                kind: "app",
                detail: calculator.clone(),
                icons: vec![IconRef::App {
                    path: calculator.clone()
                }],
                params: vec![],
                help: false,
                editable: false,
                app: Some(RowApp { path: Some(calculator) }),
                url: false,
            }]
        );
    }

    #[test]
    fn a_new_command_for_an_app_uses_its_name_unless_that_means_another_app() {
        // Arrange: two apps of one name.
        let fixture = Fixture::new();
        let mut session = fixture.session(Os::Windows);
        let app = |name: &str, id: &str| InstalledApp {
            name: name.into(),
            path: format!("{}{id}", apps::APPS_FOLDER).into(),
            aliases: Vec::new(),
        };
        let reading = session.reading();
        session.apply(Read {
            number: reading.number,
            icons: reading.store.load_icons(),
            commands: reading.store.load_commands(),
            usage: Usage::default(),
            apps: Some(vec![
                app("Notes", "First!App"),
                app("Notes", r"C:\Notes\notes.exe"),
                app("Clock", "Clock!App"),
            ]),
        });
        let id = |id: &str| format!("{APP_ID_PREFIX}{}{id}", apps::APPS_FOLDER);

        // Act
        let clock = session.new_app(&id("Clock!App")).unwrap();
        let second = session.new_app(&id(r"C:\Notes\notes.exe")).unwrap();
        let rows = session.search("clock");

        // Assert
        assert_eq!((clock.title.as_str(), clock.app.as_str()), ("Clock", "Clock"));
        assert_eq!(session.new_app(&id("First!App")).unwrap().app, "Notes");
        assert_eq!(second.app, r"shell:AppsFolder\C:\Notes\notes.exe");
        assert_eq!(rows[0].app, Some(RowApp { path: None }));
        assert_eq!(
            session.app_file(&id(r"C:\Notes\notes.exe")),
            Ok(PathBuf::from(r"C:\Notes\notes.exe"))
        );
        assert!(session.app_file(&id("Clock!App")).is_err());
        assert!(session.new_app(&id("Gone!App")).is_err());
    }

    #[test]
    fn a_url_is_copied_with_the_values_typed() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command(
            "repo",
            "title: Repo\nkeyword: gh\ntype: url\nurl: https://github.com/{name}\nparams:\n  - name: name\n",
        );
        fixture.command("deploy", "title: Deploy\ntype: script\nrun: fab deploy\n");
        let mut session = fixture.session(Os::Macos);
        session.reload();

        // Act / Assert
        assert_eq!(
            session.url("repo", "gh a b"),
            Ok("https://github.com/a%20b".to_string())
        );
        assert!(session.url("deploy", "").is_err());
        assert_eq!(
            session.search("").iter().map(|row| row.url).collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn an_installed_app_can_be_planned_and_its_use_counted() {
        // Arrange
        let fixture = Fixture::new();
        let mut session = with_apps(&fixture, &["Calculator.app"]);
        let id = session.search("calc")[0].id.clone();

        // Act
        let plan = session.plan(&id, "", None, None);
        session.record_use(&id).unwrap();

        // Assert
        let Ok(Plan::Spawn(process)) = plan else {
            panic!("{plan:?}")
        };
        assert_eq!(process.program, "/usr/bin/open");
        assert_eq!(
            process.args[1],
            fixture
                .dir
                .path()
                .join("Applications")
                .join("Calculator.app")
                .display()
                .to_string()
        );
        assert_eq!(
            Usage::load(&fixture.dir.path().join("state").join(USAGE_FILE)).count(&id),
            1
        );
    }

    #[test]
    fn an_app_a_command_opens_as_it_is_is_listed_once_with_its_icon() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("chat", "title: Team chat\nkeyword: chat\ntype: app\napp: Messenger\n");
        fixture.command(
            "editor-new",
            "title: New editor window\ntype: app\napp: Editor\nargs: [--new]\n",
        );
        let mut session = with_apps(&fixture, &["Messenger.app", "Editor.app"]);
        let messenger = fixture
            .dir
            .path()
            .join("Applications")
            .join("Messenger.app")
            .display()
            .to_string();

        // Act
        let messenger_rows = session.search("messenger");
        let chat_rows = session.search("chat");
        let editor_rows = session.search("editor");

        // Assert
        assert!(
            messenger_rows.iter().all(|row| row.title != "Messenger"),
            "{messenger_rows:?}"
        );
        assert_eq!(chat_rows[0].id, "chat");
        assert_eq!(chat_rows[0].icons, [IconRef::App { path: messenger }]);
        // A command that passes arguments does not hide the plain app.
        assert!(editor_rows.iter().any(|row| row.title == "Editor"), "{editor_rows:?}");
    }

    #[test]
    fn flintkeys_own_commands_are_listed_on_every_os_once_something_is_typed() {
        for os in [Os::Macos, Os::Windows, Os::Linux] {
            // Arrange
            let fixture = Fixture::new();
            let mut session = Session::new(
                fixture.dir.path().join("config"),
                &fixture.dir.path().join("state"),
                PathBuf::from("/Users/me"),
                os,
            )
            .with_app_folders(Vec::new());
            session.reload();

            // Act
            let empty = session.search("");
            let config = session.search("config");
            let add = session.search("add command Team Wiki");

            // Assert
            assert!(empty.is_empty(), "{os:?}: {empty:?}");
            assert_eq!(config[0].id, "flintkey:settings", "{os:?}");
            assert_eq!(
                (config[0].kind, config[0].detail.as_str()),
                ("flintkey", "Open the settings window")
            );
            assert_eq!(add[0].id, "flintkey:new-command", "{os:?}");
            assert_eq!(
                add[0].params,
                [RowParam {
                    name: "title".into(),
                    required: false
                }]
            );
            assert_eq!(
                session.own_request("flintkey:new-command", "add command Team Wiki"),
                Some(builtin::Request::NewCommand {
                    title: "Team Wiki".into()
                })
            );
            // Nothing is launched for them.
            assert!(session.plan("flintkey:settings", "config", None, None).is_err());
        }
    }

    #[test]
    fn destinations_are_offered_only_when_nothing_matches_what_is_typed() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command(
            "wiki",
            "title: Team wiki\nkeyword: wiki\ntype: url\nurl: https://wiki.example.com/\n",
        );
        let mut mac = Session::new(
            fixture.dir.path().join("config"),
            &fixture.dir.path().join("state"),
            PathBuf::from("/Users/me"),
            Os::Macos,
        )
        .with_app_folders(Vec::new());
        mac.reload();
        let mut windows = fixture.session(Os::Windows);
        windows.reload();

        // Act
        let empty = mac.search("");
        let matching = mac.search("wiki");
        let nothing = mac.search("今日の天気");
        let elsewhere = windows.search("今日の天気");

        // Assert
        assert!(empty.iter().all(|row| row.kind != "send"), "{empty:?}");
        assert_eq!(matching.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["wiki"]);
        assert_eq!(
            nothing
                .iter()
                .map(|row| (&row.id[..7], row.title.as_str(), row.kind))
                .collect::<Vec<_>>(),
            [
                ("send:0:", "Search Google", "send"),
                ("send:1:", "Send to ChatGPT", "send"),
                ("send:2:", "Send to Claude", "send"),
                ("send:3:", "Send to Spotlight", "send"),
            ]
        );
        assert_eq!(
            nothing[0].icons,
            [IconRef::Favicon {
                url: "https://www.google.com/".into()
            }]
        );
        // Only macOS has Spotlight; the others keep their ids.
        assert_eq!(ids(&elsewhere), ids(&nothing)[..3]);
    }

    #[test]
    fn the_typed_text_is_handed_to_the_destination_chosen() {
        // Arrange
        let fixture = Fixture::new();
        fixture.settings("send_to:\n  - title: Wiki\n    url: https://wiki.example.com/?q={query}\n  - title: Spotlight\n    spotlight: true\n");
        let mut mac = fixture.session(Os::Macos);
        mac.reload_settings();
        mac.reload();
        let mut linux = fixture.session(Os::Linux);
        linux.reload_settings();
        linux.reload();

        let shown = mac.search("nothing matches this");
        let (wiki, spotlight_row) = (shown[0].id.clone(), shown[1].id.clone());

        // Act
        let web = mac.handover(&wiki, " a b ", None);
        let spotlight = mac.handover(&spotlight_row, "決算", None);
        let spotlight_elsewhere = linux.handover(&spotlight_row, "決算", None);
        let gone = mac.handover("send:7:00000000", "x", None);
        let not_one = mac.handover("wiki", "x", None);

        // Assert
        assert_eq!(
            web,
            Some(Ok(Handover::Launch(Action::Url {
                url: "https://wiki.example.com/?q=a%20b".into()
            })))
        );
        assert_eq!(spotlight, Some(Ok(Handover::Spotlight("決算".into()))));
        assert!(matches!(spotlight_elsewhere, Some(Err(_))), "{spotlight_elsewhere:?}");
        assert!(matches!(gone, Some(Err(_))), "{gone:?}");
        assert_eq!(not_one, None);
        // The settings change while the list is shown: the row no longer names what stands at its position.
        fixture.settings("send_to:\n  - title: Elsewhere\n    url: https://elsewhere.example.com/?q={query}\n");
        mac.reload_settings();
        let stale = mac.handover(&wiki, "a private note", None);
        assert_eq!(
            stale,
            Some(Err(
                "The destinations changed since the list was shown; choose again".to_string()
            ))
        );
        // With `send_to: []` nothing is offered.
        fixture.settings("send_to: []\n");
        mac.reload_settings();
        assert!(mac.search("nothing matches this").is_empty());
    }

    #[test]
    fn a_destination_whose_command_cannot_quote_the_text_is_warned_about() {
        // Arrange
        let fixture = Fixture::new();
        fixture.settings("send_to:\n  - title: Risky\n    run: echo \"$(printf %s {query})\"\n  - title: Fine\n    run: ~/bin/note {query}\n");
        let mut session = fixture.session(Os::Macos);

        // Act
        session.reload_settings();
        session.reload();

        // Assert
        let warnings = session.warnings();
        // One for each kind of shell the command may meet.
        assert!(!warnings.is_empty());
        for warning in &warnings {
            assert!(
                warning.starts_with("settings.yaml: `send_to` \"Risky\": `{query}` is inside"),
                "{warning}"
            );
        }
        assert_eq!(session.problems(), Vec::<String>::new());
    }

    // Windows has no file names with `:`.
    #[cfg(unix)]
    #[test]
    fn a_command_file_with_a_built_in_id_replaces_the_built_in_command() {
        // Arrange: a file name with `:`, which Flintkey never writes.
        let fixture = Fixture::new();
        fixture.command(
            "flintkey:settings",
            "title: My settings page\nkeyword: config\ntype: url\nurl: https://example.com/settings\n",
        );
        let mut session = Session::new(
            fixture.dir.path().join("config"),
            &fixture.dir.path().join("state"),
            PathBuf::from("/Users/me"),
            Os::Linux,
        );
        session.reload();

        // Act
        let rows = session.search("config");
        let with_the_id: Vec<&Row> = rows.iter().filter(|row| row.id == "flintkey:settings").collect();

        // Assert
        assert_eq!(with_the_id.len(), 1, "{rows:?}");
        assert_eq!(
            (with_the_id[0].title.as_str(), with_the_id[0].kind),
            ("My settings page", "url")
        );
        // The settings window cannot open a file whose name has `:`.
        assert!(!with_the_id[0].editable);
        assert_eq!(session.own_request("flintkey:settings", "config"), None);
        assert!(session.plan("flintkey:settings", "config", None, None).is_ok());
    }

    #[test]
    fn built_in_commands_are_found_by_keyword_and_hide_the_app_they_open() {
        // Arrange
        let fixture = Fixture::new();
        let mut session = Session::new(
            fixture.dir.path().join("config"),
            &fixture.dir.path().join("state"),
            PathBuf::from("/Users/me"),
            Os::Macos,
        )
        .with_app_folders(vec![PathBuf::from("/System/Applications")]);
        session.reload();

        // Act
        let empty = session.search("");
        let lock = session.search("lock");
        let settings = session.search("settings");
        let short = session.search("se");

        // Assert
        assert!(empty.is_empty(), "{empty:?}");
        assert_eq!(lock[0].id, "system:lock");
        // A built-in command has no file to open in the settings window.
        assert!(!lock[0].editable);
        assert_eq!(settings[0].id, "system:settings");
        assert_eq!(short[0].id, "system:settings");
        // On a Mac, the System Settings app itself is listed once, as the built-in command.
        assert_eq!(settings.iter().filter(|row| row.title == "System Settings").count(), 1);
        let plan = session.plan("system:lock", "", None, None).unwrap();
        assert!(matches!(plan, Plan::Spawn(_)), "{plan:?}");
    }

    // Reads the real System Settings bundle, which only a Mac has.
    #[cfg(target_os = "macos")]
    #[test]
    fn settings_pane_rows_show_the_system_settings_icon() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command(
            "sharing",
            "title: Sharing\ntype: url\nurl: x-apple.systempreferences:com.apple.Sharing-Settings.extension\n",
        );
        let mut session = Session::new(
            fixture.dir.path().join("config"),
            &fixture.dir.path().join("state"),
            PathBuf::from("/Users/me"),
            Os::Macos,
        )
        .with_app_folders(vec![PathBuf::from("/System/Applications")]);
        session.reload();

        // Act
        let bluetooth = session.search("bluetooth");
        let sharing = session.search("sharing");

        // Assert
        let settings_icon = [IconRef::App {
            path: flintkey_core::system::SYSTEM_SETTINGS.into(),
        }];
        assert_eq!(bluetooth[0].id, "system:settings-bluetooth");
        assert_eq!(bluetooth[0].icons, settings_icon);
        let sharing = sharing.iter().find(|row| row.id == "sharing").unwrap();
        assert_eq!(sharing.icons, settings_icon);
    }

    #[test]
    fn the_shell_is_asked_only_in_the_background_and_not_again_right_away() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("shared", "title: Editor\ntype: app\napp: Visual Studio Code\n");
        let mut session = Session::new(
            fixture.dir.path().join("config"),
            &fixture.dir.path().join("state"),
            PathBuf::from("/Users/me"),
            Os::Windows,
        );
        let shell_app = |name: &str, id: &str| apps::ShellItem {
            name: name.into(),
            id: id.into(),
            target: None,
        };
        let settings = flintkey_core::system::WINDOWS_SETTINGS;
        let listed = apps::from_shell(vec![
            shell_app("メモ帳", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"),
            shell_app("Visual Studio Code", "Microsoft.VisualStudioCode"),
            shell_app("設定", settings.strip_prefix(apps::APPS_FOLDER).unwrap()),
        ]);

        // Act
        session.reload();
        let first = session.reading();
        let asks_at_first = first.app_source == Some(AppSource::Shell);
        session.apply(Read {
            number: first.number,
            icons: first.store.load_icons(),
            commands: first.store.load_commands(),
            usage: Usage::default(),
            apps: Some(listed),
        });
        let asks_again = session.reading().app_source.is_some();
        session.reload();
        let apps_after_reload = session.apps.len();
        session.shell_apps_read = Instant::now().checked_sub(SHELL_APPS_KEPT);
        let asks_later = session.reading().app_source.is_some();

        // Assert
        assert!(asks_at_first);
        assert!(!asks_again);
        assert_eq!(apps_after_reload, 3);
        assert!(asks_later);
        let notepad = session.search("notepad");
        assert_eq!(notepad[0].title, "メモ帳");
        assert_eq!(
            session.plan(&notepad[0].id, "", None, None),
            Ok(Plan::Open {
                target: r"shell:AppsFolder\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into()
            })
        );
        // A command naming the app as the Start menu does hides the app's row, so it must open the app itself.
        assert_eq!(
            session.plan("shared", "", None, None),
            Ok(Plan::Open {
                target: r"shell:AppsFolder\Microsoft.VisualStudioCode".into()
            })
        );
        // The built-in command stands in for the app it opens, under the app's name too; pages show its icon.
        assert_eq!(ids(&session.search("設定")), ["system:settings"]);
        let bluetooth = session.search("bluetooth");
        assert_eq!(bluetooth[0].id, "system:settings-bluetooth");
        assert_eq!(bluetooth[0].icons, [IconRef::App { path: settings.into() }]);
    }

    #[test]
    fn linux_has_no_app_search() {
        // Arrange
        let fixture = Fixture::new();
        let mut session = Session::new(
            fixture.dir.path().join("config"),
            &fixture.dir.path().join("state"),
            PathBuf::from("/home/me"),
            Os::Linux,
        );

        // Act
        session.reload();

        // Assert
        assert!(session.apps.is_empty());
    }

    #[test]
    fn icons_come_in_order_own_then_favicon_or_app_then_tag() {
        // Arrange
        let fixture = Fixture::new();
        fs::write(
            fixture.dir.path().join("config/icons.yaml"),
            "icons:\n  - name: star\n    url: https://example.com/star.png\ntags:\n  work: briefcase.svg\n",
        )
        .unwrap();
        fixture.command(
            "site",
            "title: Site\ntype: url\nurl: https://example.com/a\nicon: star\ntags: [misc, work]\n",
        );
        fixture.command("deploy", "title: Deploy\ntype: script\nrun: fab deploy\ntags: work\n");
        fixture.command("notes", "title: Notes\ntype: script\nrun: x\n");
        let mut session = fixture.session(Os::Macos);
        session.reload();
        let mut icons = |id: &str| session.search("").into_iter().find(|row| row.id == id).unwrap().icons;
        let briefcase = fixture
            .dir
            .path()
            .join("config")
            .join("icons")
            .join("briefcase.svg")
            .display()
            .to_string();

        // Act / Assert
        assert_eq!(
            icons("site"),
            [
                IconRef::Url {
                    url: "https://example.com/star.png".into()
                },
                IconRef::Favicon {
                    url: "https://example.com/".into()
                },
                IconRef::File {
                    path: briefcase.clone()
                },
            ]
        );
        assert_eq!(icons("deploy"), [IconRef::File { path: briefcase }]);
        assert_eq!(icons("notes"), []);
        assert!(session.problems().is_empty(), "{:?}", session.problems());
    }

    #[test]
    fn unusable_icon_values_are_reported_and_left_out() {
        // Arrange
        let fixture = Fixture::new();
        fs::write(
            fixture.dir.path().join("config/icons.yaml"),
            "tags:\n  work: ../secret.png\n",
        )
        .unwrap();
        fixture.command(
            "deploy",
            "title: Deploy\ntype: script\nrun: fab deploy\nicon: ../../x.png\ntags: work\n",
        );
        let mut session = fixture.session(Os::Macos);

        // Act
        session.reload();

        // Assert
        assert_eq!(session.search("")[0].icons, []);
        let problems = session.problems();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems[0].starts_with("commands/deploy.yaml: icon `../../x.png`"),
            "{problems:?}"
        );
        assert!(
            problems[1].starts_with("icons.yaml: icon `../secret.png`"),
            "{problems:?}"
        );
    }

    #[test]
    fn a_reading_that_finishes_after_a_newer_one_is_dropped() {
        // Arrange: a reading starts, the file changes, and a second reading starts and is applied first.
        let fixture = Fixture::new();
        fixture.command("site", "title: Old title\ntype: url\nurl: https://example.com\n");
        let mut session = fixture.session(Os::Macos);
        let older = session.reading().read();
        fixture.command("site", "title: New title\ntype: url\nurl: https://example.com\n");
        let newer = session.reading().read();

        // Act
        let newer_applied = session.apply(newer);
        let older_applied = session.apply(older);

        // Assert
        assert!(newer_applied);
        assert!(!older_applied);
        assert_eq!(session.search("")[0].title, "New title");
    }

    #[test]
    fn a_synchronous_reload_supersedes_readings_still_in_flight() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("site", "title: Site\ntype: url\nurl: https://example.com\n");
        let mut session = fixture.session(Os::Macos);
        let in_flight = session.reading().read();
        fixture.command(
            "site",
            "title: Site\nenabled: false\ntype: url\nurl: https://example.com\n",
        );

        // Act
        session.reload();
        let applied = session.apply(in_flight);

        // Assert
        assert!(!applied);
        assert!(session.search("").is_empty());
    }

    #[test]
    fn disabled_commands_are_neither_listed_nor_given_their_hotkey() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command(
            "on",
            "title: On\nhotkey: ctrl+alt+cmd+o\ntype: url\nurl: https://example.com\n",
        );
        fixture.command(
            "off",
            "title: Off\nenabled: 0\nkeyword: off\nhotkey: ctrl+alt+cmd+f\ntype: url\nurl: https://example.com\n",
        );
        let mut session = fixture.session(Os::Macos);

        // Act
        session.reload();

        // Assert
        assert_eq!(ids(&session.search("")), ["on"]);
        // Nothing matches, so only the places the text can be sent to are offered.
        assert!(session.search("off").iter().all(|row| row.kind == "send"));
        assert_eq!(session.hotkeys(), [("on".to_string(), "ctrl+alt+cmd+o".to_string())]);
        assert_eq!(session.problems(), Vec::<String>::new());
    }

    #[test]
    fn commands_for_another_os_are_left_out() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command(
            "mac",
            "title: Mac only\ntype: url\nurl: https://example.com\nwhen:\n  os: [macos]\n",
        );
        fixture.command(
            "win",
            "title: Windows only\ntype: url\nurl: https://example.com\nwhen:\n  os: [windows]\n",
        );
        fixture.command("any", "title: Anywhere\ntype: url\nurl: https://example.com\n");
        let mut session = fixture.session(Os::Windows);
        session.reload();

        // Act
        let rows = session.search("");

        // Assert
        assert_eq!(ids(&rows), ["any", "win"]);
    }

    #[test]
    fn broken_files_are_reported_and_do_not_hide_valid_ones() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("good", "title: Good\ntype: url\nurl: https://example.com\n");
        fixture.command("bad", "title: Bad\ntype: url\n");
        let mut session = fixture.session(Os::Macos);

        // Act
        session.reload();

        // Assert
        assert_eq!(ids(&session.search("")), ["good"]);
        let problems = session.problems();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("commands/bad.yaml: "), "{problems:?}");
        assert!(problems[0].contains("url"), "{problems:?}");
    }

    #[test]
    fn fixing_a_broken_file_clears_its_problem_on_reload() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("bad", "title: Bad\ntype: url\n");
        let mut session = fixture.session(Os::Macos);
        session.reload();
        assert_eq!(session.problems().len(), 1);

        // Act
        fixture.command("bad", "title: Bad\ntype: url\nurl: https://example.com\n");
        session.reload();

        // Assert
        assert_eq!(session.problems(), Vec::<String>::new());
        assert_eq!(ids(&session.search("")), ["bad"]);
    }

    #[test]
    fn missing_config_folder_is_an_empty_session_without_problems() {
        // Arrange
        let dir = TempDir::new().unwrap();
        let mut session = Session::new(
            dir.path().join("absent"),
            &dir.path().join("state"),
            PathBuf::from("/Users/me"),
            Os::Macos,
        )
        .with_app_folders(Vec::new())
        .without_system();

        // Act
        session.reload_settings();
        session.reload();

        // Assert
        assert_eq!(session.search(""), Vec::<Row>::new());
        assert_eq!(session.problems(), Vec::<String>::new());
        assert_eq!(*session.settings(), Settings::default());
    }

    #[test]
    fn invalid_settings_keep_the_last_good_ones_and_report_the_problem() {
        // Arrange
        let fixture = Fixture::new();
        fixture.settings("hotkey: ctrl+shift+k\n");
        let mut session = fixture.session(Os::Macos);
        session.reload_settings();
        assert_eq!(session.settings().hotkey, "ctrl+shift+k");

        // Act
        fixture.settings("hotkey: ctrl+shift+k\nwindow:\n  display: nowhere\n");
        session.reload_settings();

        // Assert
        assert_eq!(session.settings().hotkey, "ctrl+shift+k");
        let problems = session.problems();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("settings.yaml: line 3"), "{problems:?}");
    }

    #[test]
    fn settings_problem_disappears_once_the_file_is_fixed() {
        // Arrange
        let fixture = Fixture::new();
        fixture.settings("window:\n  display: nowhere\n");
        let mut session = fixture.session(Os::Macos);
        session.reload_settings();
        assert_eq!(session.problems().len(), 1);

        // Act
        fixture.settings("window:\n  display: primary\n");
        session.reload_settings();

        // Assert
        assert_eq!(session.problems(), Vec::<String>::new());
        assert_eq!(session.settings().display, flintkey_core::settings::Display::Primary);
    }

    #[test]
    fn hotkeys_come_from_the_commands_of_this_os_in_id_order() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command(
            "b",
            "title: B\nhotkey: ctrl+alt+cmd+b\ntype: url\nurl: https://example.com\n",
        );
        fixture.command(
            "a",
            "title: A\nhotkey: ctrl+alt+cmd+a\ntype: url\nurl: https://example.com\n",
        );
        fixture.command("none", "title: N\ntype: url\nurl: https://example.com\n");
        fixture.command(
            "win",
            "title: W\nhotkey: ctrl+alt+w\ntype: url\nurl: https://example.com\nwhen:\n  os: windows\n",
        );
        let mut session = fixture.session(Os::Macos);

        // Act
        session.reload();

        // Assert
        assert_eq!(
            session.hotkeys(),
            [
                ("a".to_string(), "ctrl+alt+cmd+a".to_string()),
                ("b".to_string(), "ctrl+alt+cmd+b".to_string())
            ]
        );
    }

    #[test]
    fn plan_uses_the_machine_and_the_terminal_from_settings() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("logs", "title: Logs\ntype: terminal\nrun: tail -f log\n");
        fixture.settings("terminal:\n  app: windows-terminal\n");
        let mut session = fixture.session(Os::Windows);
        session.reload_settings();
        session.reload();

        // Act
        let plan = session.plan("logs", "", None, None).unwrap();

        // Assert
        let Plan::Spawn(process) = plan else {
            panic!("expected a process, got {plan:?}");
        };
        assert_eq!(process.program, "wt.exe");
    }

    #[test]
    fn plan_reports_a_terminal_setting_that_this_os_does_not_have() {
        // Arrange: settings choosing Windows Terminal, used on macOS. Ignoring them would quietly use Terminal.app.
        let fixture = Fixture::new();
        fixture.command("logs", "title: Logs\ntype: terminal\nrun: tail -f log\n");
        fixture.settings("terminal:\n  app: windows-terminal\n");
        let mut session = fixture.session(Os::Macos);
        session.reload_settings();
        session.reload();

        // Act
        let result = session.plan("logs", "", None, None);

        // Assert
        let message = result.unwrap_err();
        assert!(message.contains("windows-terminal"), "{message}");
    }

    #[test]
    fn problems_list_settings_before_commands() {
        // Arrange
        let fixture = Fixture::new();
        fixture.settings("window:\n  display: nowhere\n");
        fixture.command("bad", "title: Bad\ntype: url\n");
        let mut session = fixture.session(Os::Macos);

        // Act
        session.reload();
        session.reload_settings();

        // Assert
        let problems = session.problems();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("settings.yaml: "), "{problems:?}");
        assert!(problems[1].starts_with("commands/bad.yaml: "), "{problems:?}");
    }

    #[test]
    fn plan_for_a_command_deleted_after_the_list_was_shown_is_an_error() {
        // Arrange
        let fixture = Fixture::new();
        let mut session = fixture.session(Os::Macos);
        session.reload();

        // Act
        let result = session.plan("gone", "", None, None);

        // Assert
        assert_eq!(result.unwrap_err(), "`gone` no longer exists");
    }

    #[test]
    fn recorded_use_moves_the_command_up_and_survives_a_new_session() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("alpha", "title: Alpha\ntype: url\nurl: https://example.com/a\n");
        fixture.command("beta", "title: Beta\ntype: url\nurl: https://example.com/b\n");
        let mut session = fixture.session(Os::Macos);
        session.reload();
        assert_eq!(ids(&session.search("")), ["alpha", "beta"]);

        // Act
        session.record_use("beta").unwrap();

        // Assert
        assert_eq!(ids(&session.search("")), ["beta", "alpha"]);
        let mut fresh = fixture.session(Os::Macos);
        fresh.reload();
        assert_eq!(ids(&fresh.search("")), ["beta", "alpha"]);
    }

    #[test]
    fn recording_a_use_keeps_counts_written_by_another_process() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("alpha", "title: Alpha\ntype: url\nurl: https://example.com/a\n");
        fixture.command("beta", "title: Beta\ntype: url\nurl: https://example.com/b\n");
        let mut session = fixture.session(Os::Macos);
        session.reload();
        let mut other = fixture.session(Os::Macos);
        other.record_use("beta").unwrap();
        other.record_use("beta").unwrap();

        // Act
        session.record_use("alpha").unwrap();

        // Assert
        assert_eq!(ids(&session.search("")), ["beta", "alpha"]);
    }

    const GITHUB: &str = "\
title: GitHub
keyword: gh
params:
  - name: repo
type: script
run: open https://github.com/x/{repo}
env:
  TOKEN: op://Private/GitHub/token
  STAGE: dev
help: Opens a repository.
help_run: gh repo list x
";

    #[test]
    fn values_typed_after_the_keyword_reach_the_command() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("github", GITHUB);
        let mut session = fixture.session(Os::Linux);
        session.reload();

        // Act
        let with_value = session.plan("github", "GH flint key", Some("/bin/sh"), None).unwrap();
        let picked_from_the_list = session.plan("github", "git", Some("/bin/sh"), None).unwrap();

        // Assert
        let run = |plan: Plan| match plan {
            Plan::Spawn(process) => process.args.last().cloned().unwrap(),
            other => panic!("{other:?}"),
        };
        assert_eq!(run(with_value), "open https://github.com/x/'flint key'");
        assert_eq!(run(picked_from_the_list), "open https://github.com/x/");
    }

    #[test]
    fn a_missing_required_value_stops_the_run_with_a_reason() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command(
            "github",
            &GITHUB.replace("  - name: repo\n", "  - name: repo\n    required: true\n"),
        );
        let mut session = fixture.session(Os::Linux);
        session.reload();

        // Act
        let result = session.plan("github", "gh", None, None);

        // Assert
        assert_eq!(result, Err("type a value for `repo` after the keyword".to_string()));
    }

    #[test]
    fn rows_say_which_parameters_and_help_a_command_has() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("github", GITHUB);
        let mut session = fixture.session(Os::Linux);
        session.reload();

        // Act
        let rows = session.search("gh x");

        // Assert
        assert_eq!(
            (rows[0].params.clone(), rows[0].help),
            (
                vec![RowParam {
                    name: "repo".into(),
                    required: false
                }],
                true
            )
        );
    }

    #[test]
    fn help_run_is_planned_without_secrets_and_remembered_until_the_files_are_read_again() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("github", GITHUB);
        let mut session = fixture.session(Os::Linux);
        session.reload();

        // Act
        let first = session.help("github", Some("/bin/sh"), None).unwrap().unwrap();
        let HelpOutput::Run { process, reading } = first.output else {
            panic!("expected help_run to be run");
        };
        session.remember_help("github", reading, Ok("usage".into()));
        let second = session.help("github", None, None).unwrap().unwrap();
        session.reload();
        let after_reload = session.help("github", None, None).unwrap().unwrap();

        // Assert
        assert_eq!(first.text.as_deref(), Some("Opens a repository."));
        assert_eq!(process.args, ["-c", "gh repo list x"]);
        assert_eq!(process.env, [("STAGE".to_string(), "dev".to_string())]);
        assert!(matches!(second.output, HelpOutput::Known(Ok(ref text)) if text == "usage"));
        assert!(matches!(after_reload.output, HelpOutput::Run { .. }));
    }

    #[test]
    fn help_from_a_run_that_outlived_a_reload_is_dropped() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("github", GITHUB);
        let mut session = fixture.session(Os::Linux);
        session.reload();
        let HelpOutput::Run { reading, .. } = session.help("github", None, None).unwrap().unwrap().output else {
            panic!("expected help_run to be run");
        };
        session.reload();

        // Act
        session.remember_help("github", reading, Ok("old".into()));

        // Assert
        assert!(matches!(
            session.help("github", None, None).unwrap().unwrap().output,
            HelpOutput::Run { .. }
        ));
    }

    #[test]
    fn a_command_without_help_has_none() {
        // Arrange
        let fixture = Fixture::new();
        fixture.command("logs", "title: Logs\ntype: terminal\nrun: tail -f log\n");
        let mut session = fixture.session(Os::Linux);
        session.reload();

        // Act
        let help = session.help("logs", None, None);

        // Assert
        assert!(matches!(help, Ok(None)));
    }

    #[test]
    fn help_run_keeps_a_folder_with_braces_unless_a_parameter_makes_it() {
        // Arrange
        let fixture = Fixture::new();
        let source = |cwd: &str| {
            format!(
                "title: A\nkeyword: a\nparams:\n  - name: dir\ntype: script\nrun: ls {{dir}}\ncwd: {cwd}\nhelp_run: ls\n"
            )
        };
        fixture.command("literal", &source("/tmp/{archive}"));
        fixture.command("made", &source("/tmp/{dir}"));
        let mut session = fixture.session(Os::Linux);
        session.reload();
        let cwd = |id: &str| match session.help(id, None, None).unwrap().unwrap().output {
            HelpOutput::Run { process, .. } => process.cwd,
            _ => panic!("expected help_run to be run"),
        };

        // Act / Assert
        assert_eq!(cwd("literal"), Some(PathBuf::from("/tmp/{archive}")));
        assert_eq!(cwd("made"), None);
    }
}
