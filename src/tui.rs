use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Tabs, Wrap};
use ratatui::Frame;

use crate::global_config::GlobalConfig;
use crate::hash;
use crate::history::ChangeKind;
use crate::i18n::{self, Key, Locale, Vars};
use crate::repo::Repo;

fn change_kind(kind: ChangeKind, locale: Locale) -> String {
    let key = match kind {
        ChangeKind::Added => Key::ChangeAdded,
        ChangeKind::Deleted => Key::ChangeDeleted,
        ChangeKind::Content => Key::ChangeContent,
        ChangeKind::Metadata => Key::ChangeMetadata,
        ChangeKind::Type => Key::ChangeType,
    };
    i18n::t(locale, key, &Vars::new())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Status,
    Log,
    Branches,
    Files,
}

impl Tab {
    fn next(self) -> Self {
        match self {
            Tab::Status => Tab::Log,
            Tab::Log => Tab::Branches,
            Tab::Branches => Tab::Files,
            Tab::Files => Tab::Status,
        }
    }

    fn prev(self) -> Self {
        match self {
            Tab::Status => Tab::Files,
            Tab::Log => Tab::Status,
            Tab::Branches => Tab::Log,
            Tab::Files => Tab::Branches,
        }
    }

    fn index(self) -> usize {
        match self {
            Tab::Status => 0,
            Tab::Log => 1,
            Tab::Branches => 2,
            Tab::Files => 3,
        }
    }
}

struct Theme {
    bg: Color,
    text: Color,
    muted: Color,
    accent: Color,
    good: Color,
    warn: Color,
    bad: Color,
    border: Color,
    panel: Color,
    panel_alt: Color,
}

impl Theme {
    fn dark() -> Self {
        Self {
            bg: Color::Rgb(14, 19, 32),
            text: Color::Rgb(230, 237, 247),
            muted: Color::Rgb(154, 168, 190),
            accent: Color::Rgb(255, 180, 84),
            good: Color::Rgb(79, 209, 165),
            warn: Color::Rgb(255, 180, 84),
            bad: Color::Rgb(255, 107, 107),
            border: Color::Rgb(67, 84, 112),
            panel: Color::Rgb(24, 32, 51),
            panel_alt: Color::Rgb(30, 40, 62),
        }
    }

    fn light() -> Self {
        Self {
            bg: Color::Rgb(245, 247, 250),
            text: Color::Rgb(24, 32, 51),
            muted: Color::Rgb(82, 96, 118),
            accent: Color::Rgb(176, 98, 0),
            good: Color::Rgb(24, 128, 92),
            warn: Color::Rgb(176, 98, 0),
            bad: Color::Rgb(176, 32, 32),
            border: Color::Rgb(184, 196, 214),
            panel: Color::Rgb(255, 255, 255),
            panel_alt: Color::Rgb(235, 240, 246),
        }
    }

    fn from_config(cfg: &GlobalConfig) -> Self {
        match cfg.ui.theme.as_str() {
            "volt-light" => Self::light(),
            _ => Self::dark(),
        }
    }
}

struct UiText {
    app: &'static str,
    status: &'static str,
    log: &'static str,
    branches: &'static str,
    files: &'static str,
    quit: &'static str,
    refresh: &'static str,
    help: &'static str,
    add_action: &'static str,
    commit_action: &'static str,
    branch_action: &'static str,
    prompt_commit: &'static str,
    prompt_branch: &'static str,
    committed: &'static str,
    branch_created: &'static str,
    added: &'static str,
    action_failed: &'static str,
    no_repository_action: &'static str,
    config_reloaded: &'static str,
    refreshed: &'static str,
    clean: &'static str,
    staged: &'static str,
    unstaged: &'static str,
    untracked: &'static str,
    conflicts: &'static str,
    no_repo: &'static str,
    no_commits: &'static str,
    no_branches: &'static str,
    no_files: &'static str,
    live_reload: &'static str,
    on: &'static str,
    off: &'static str,
    repo: &'static str,
    branch: &'static str,
    help_title: &'static str,
    help_body: &'static str,
}

fn text(locale: Locale) -> UiText {
    match locale {
        Locale::Ru => UiText {
            app: "Volt",
            status: "Статус",
            log: "Журнал",
            branches: "Ветки",
            files: "Файлы",
            quit: "q выход",
            refresh: "r обновить",
            help: "? помощь",
            add_action: "a добавить всё",
            commit_action: "c коммит",
            branch_action: "b ветка",
            prompt_commit: "Сообщение коммита",
            prompt_branch: "Имя новой ветки",
            committed: "Создан коммит",
            branch_created: "Создана ветка",
            added: "Файлы добавлены",
            action_failed: "Ошибка",
            no_repository_action: "Действие недоступно без репозитория",
            config_reloaded: "Конфиг обновлён",
            refreshed: "Обновлено",
            clean: "Рабочее дерево чисто",
            staged: "В индексе",
            unstaged: "Не в индексе",
            untracked: "Не отслеживаются",
            conflicts: "Конфликты",
            no_repo: "Репозиторий Volt не найден",
            no_commits: "Коммитов ещё нет",
            no_branches: "Ветки не найдены",
            no_files: "Индекс пуст",
            live_reload: "live reload",
            on: "вкл",
            off: "выкл",
            repo: "Репозиторий",
            branch: "Ветка",
            help_title: "Клавиши",
            help_body: "Tab/Shift+Tab или h/l — вкладки\nj/k или стрелки — прокрутка\nr — обновить данные\na — добавить всё в индекс\nc — коммит с сообщением\nb — создать ветку\n? — помощь\nq или Esc — выход\n\nГорячие клавиши работают в любой раскладке.\nTUI читает ~/.voltconfig/config.toml.\nИзменения конфига подхватываются автоматически.",
        },
        Locale::En => UiText {
            app: "Volt",
            status: "Status",
            log: "Log",
            branches: "Branches",
            files: "Files",
            quit: "q quit",
            refresh: "r refresh",
            help: "? help",
            add_action: "a add all",
            commit_action: "c commit",
            branch_action: "b branch",
            prompt_commit: "Commit message",
            prompt_branch: "New branch name",
            committed: "Committed",
            branch_created: "Branch created",
            added: "Files added",
            action_failed: "Error",
            no_repository_action: "Action needs a Volt repository",
            config_reloaded: "Config reloaded",
            refreshed: "Refreshed",
            clean: "Working tree clean",
            staged: "Staged",
            unstaged: "Not staged",
            untracked: "Untracked",
            conflicts: "Conflicts",
            no_repo: "No Volt repository found",
            no_commits: "No commits yet",
            no_branches: "No branches found",
            no_files: "Index is empty",
            live_reload: "live reload",
            on: "on",
            off: "off",
            repo: "Repo",
            branch: "Branch",
            help_title: "Keys",
            help_body: "Tab/Shift+Tab or h/l - switch tabs\nj/k or arrows - scroll\nr - refresh data\na - add all to index\nc - commit with a message\nb - create a branch\n? - help\nq or Esc - quit\n\nShortcuts work with any keyboard layout.\nTUI reads ~/.voltconfig/config.toml.\nConfig changes are picked up automatically.",
        },
    }
}

#[derive(Clone, Copy)]
enum PromptKind {
    Commit,
    Branch,
}

struct Prompt {
    kind: PromptKind,
    value: String,
}

struct App {
    tab: Tab,
    scroll: usize,
    status_msg: String,
    status_at: Option<Instant>,
    show_help: bool,
    prompt: Option<Prompt>,
    cfg: GlobalConfig,
    locale: Locale,
    repo_root: Option<PathBuf>,
    repo: Option<Repo>,
    status: Option<crate::repo::StatusReport>,
    commits: Vec<crate::meta::db::CommitRow>,
    branches: Vec<(String, crate::hash::Hash)>,
    files: Vec<crate::meta::db::EntryRow>,
    current_branch: String,
    load_error: Option<String>,
}

impl App {
    fn new(start: &Path) -> Self {
        let cfg = GlobalConfig::load();
        let locale = cfg.resolved_locale();
        let mut app = Self {
            tab: Tab::Status,
            scroll: 0,
            status_msg: String::new(),
            status_at: None,
            show_help: cfg.ui.show_help,
            prompt: None,
            cfg,
            locale,
            repo_root: None,
            repo: None,
            status: None,
            commits: Vec::new(),
            branches: Vec::new(),
            files: Vec::new(),
            current_branch: String::new(),
            load_error: None,
        };
        app.reload_repo(start);
        app
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = msg.into();
        self.status_at = Some(Instant::now());
    }

    fn reload_repo(&mut self, start: &Path) {
        match Repo::discover(start) {
            Ok(repo) => {
                self.repo_root = Some(repo.root.clone());
                self.current_branch = repo.current_branch().unwrap_or_else(|_| "-".to_string());
                self.status = repo.status().ok();
                self.commits = repo.log().unwrap_or_default();
                self.branches = repo.list_branches().unwrap_or_default();
                self.files = repo.list_entries().unwrap_or_default();
                self.repo = Some(repo);
                self.load_error = None;
            }
            Err(err) => {
                self.repo_root = None;
                self.repo = None;
                self.status = None;
                self.commits.clear();
                self.branches.clear();
                self.files.clear();
                self.current_branch = "-".to_string();
                self.load_error = Some(err.to_string());
            }
        }
    }

    fn refresh(&mut self) {
        let root = self
            .repo_root
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        self.reload_repo(&root);
        let t = text(self.locale);
        self.set_status(t.refreshed);
        crate::ux::notify_sound(&self.cfg, true);
    }

    fn reload_config(&mut self) {
        self.cfg = GlobalConfig::load();
        self.locale = self.cfg.resolved_locale();
        let t = text(self.locale);
        self.set_status(t.config_reloaded);
    }

    fn add_all(&mut self) {
        let t = text(self.locale);
        if self.repo.is_none() {
            self.set_status(t.no_repository_action);
            return;
        }
        let result = self.repo.as_mut().map(|repo| repo.add_all());
        match result {
            Some(Ok(summary)) => {
                self.set_status(format!("{}: {} file(s)", t.added, summary.files));
                crate::ux::notify_sound(&self.cfg, true);
            }
            Some(Err(err)) => {
                self.set_status(format!("{}: {err}", t.action_failed));
                crate::ux::notify_sound(&self.cfg, false);
            }
            None => {}
        }
        self.refresh_data_only();
    }

    fn start_prompt(&mut self, kind: PromptKind) {
        if self.repo.is_none() {
            let t = text(self.locale);
            self.set_status(t.no_repository_action);
            return;
        }
        self.prompt = Some(Prompt {
            kind,
            value: String::new(),
        });
    }

    fn submit_prompt(&mut self) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        let value = prompt.value.trim().to_string();
        if value.is_empty() {
            return;
        }
        let t = text(self.locale);
        if self.repo.is_none() {
            self.set_status(t.no_repository_action);
            return;
        }
        let result = self.repo.as_mut().map(|repo| match prompt.kind {
            PromptKind::Commit => repo
                .commit(&value)
                .map(|commit| {
                    format!(
                        "{} {}",
                        t.committed,
                        hash::to_hex(&commit.id[..8.min(commit.id.len())])
                    )
                })
                .map_err(|err| err.to_string()),
            PromptKind::Branch => repo
                .create_branch(&value)
                .map(|branch| format!("{}: {}", t.branch_created, branch.name))
                .map_err(|err| err.to_string()),
        });
        match result {
            Some(Ok(message)) => {
                self.set_status(message);
                crate::ux::notify_sound(&self.cfg, true);
            }
            Some(Err(message)) => {
                self.set_status(format!("{}: {message}", t.action_failed));
                crate::ux::notify_sound(&self.cfg, false);
            }
            None => {}
        }
        self.refresh_data_only();
    }

    fn refresh_data_only(&mut self) {
        if let Some(repo) = &self.repo {
            self.current_branch = repo.current_branch().unwrap_or_else(|_| "-".to_string());
            self.status = repo.status().ok();
            self.commits = repo.log().unwrap_or_default();
            self.branches = repo.list_branches().unwrap_or_default();
            self.files = repo.list_entries().unwrap_or_default();
        }
    }

    fn content_len(&self) -> usize {
        match self.tab {
            Tab::Status => {
                let mut n = 0;
                if let Some(s) = &self.status {
                    n += s.conflicts.len();
                    n += s.staged.len();
                    n += s.unstaged.len();
                    n += s.untracked.len();
                    if n == 0 {
                        1
                    } else {
                        n + 3
                    }
                } else {
                    1
                }
            }
            Tab::Log => self.commits.len().max(1),
            Tab::Branches => self.branches.len().max(1),
            Tab::Files => self.files.len().max(1),
        }
    }

    fn scroll_down(&mut self) {
        let max = self.content_len().saturating_sub(1);
        self.scroll = (self.scroll + 1).min(max);
    }

    fn scroll_up(&mut self) {
        self.scroll = self.scroll.saturating_sub(1);
    }
}

pub fn run_tui(start: &Path) -> crate::error::Result<()> {
    let mut app = App::new(start);

    enable_raw_mode().map_err(crate::error::Error::Io)?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen).map_err(crate::error::Error::Io)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = ratatui::Terminal::new(backend).map_err(crate::error::Error::Io)?;

    let (tx, rx) = mpsc::channel::<()>();
    let mut _watcher: Option<RecommendedWatcher> = None;
    if let Some(cfg_path) = GlobalConfig::path() {
        if let Some(parent) = cfg_path.parent() {
            let tx2 = tx.clone();
            if let Ok(mut watcher) =
                notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
                    if let Ok(event) = res {
                        if event.kind.is_modify()
                            || event.kind.is_create()
                            || event.kind.is_remove()
                        {
                            let _ = tx2.send(());
                        }
                    }
                })
            {
                let _ = watcher.watch(parent, RecursiveMode::NonRecursive);
                _watcher = Some(watcher);
            }
        }
    }

    let result = run_loop(&mut terminal, &mut app, &rx);

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    result
}

/// Map a typed character to the Latin key it sits on in the standard Russian
/// ЙЦУКЕН layout, so shortcuts keep working when the layout is not Latin.
fn cyrillic_shortcut(c: char) -> Option<char> {
    const LOWER: &[(char, char)] = &[
        ('й', 'q'),
        ('ц', 'w'),
        ('у', 'e'),
        ('к', 'r'),
        ('е', 't'),
        ('н', 'y'),
        ('г', 'u'),
        ('ш', 'i'),
        ('щ', 'o'),
        ('з', 'p'),
        ('х', '['),
        ('ъ', ']'),
        ('ф', 'a'),
        ('ы', 's'),
        ('в', 'd'),
        ('а', 'f'),
        ('п', 'g'),
        ('р', 'h'),
        ('о', 'j'),
        ('л', 'k'),
        ('д', 'l'),
        ('ж', ';'),
        ('э', '\''),
        ('я', 'z'),
        ('ч', 'x'),
        ('с', 'c'),
        ('м', 'v'),
        ('и', 'b'),
        ('т', 'n'),
        ('ь', 'm'),
        ('б', ','),
        ('ю', '.'),
    ];
    let lower = c.to_lowercase().next()?;
    let mapped = LOWER
        .iter()
        .find(|(from, _)| *from == lower)
        .map(|(_, to)| *to)?;
    if c.is_uppercase() {
        Some(mapped.to_ascii_uppercase())
    } else {
        Some(mapped)
    }
}

/// Ask Windows which virtual key produced this character in the active layout.
/// Cyrillic letters are handled by [`cyrillic_shortcut`]; this covers other
/// non-Latin layouts (Greek, Hebrew, ...) and anything else Windows can map.
#[cfg(windows)]
fn windows_shortcut(c: char) -> Option<char> {
    let cp = u32::from(c);
    if cp > 0xFFFF {
        return None;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetKeyboardLayout(id_thread: u32) -> *mut std::ffi::c_void;
        fn VkKeyScanExW(ch: u16, dwhkl: *mut std::ffi::c_void) -> i16;
    }

    // SAFETY: both calls are read-only queries; the layout handle comes from
    // the current thread and the character fits in a single UTF-16 unit.
    unsafe {
        let layout = GetKeyboardLayout(0);
        let scan = VkKeyScanExW(cp as u16, layout);
        if scan == -1 {
            return None;
        }
        let scan = scan as u16;
        let vk = (scan & 0xFF) as u8;
        if !vk.is_ascii_uppercase() {
            return None;
        }
        let letter = (b'a' + (vk - b'A')) as char;
        let shifted = scan & 0x0100 != 0;
        Some(if shifted {
            letter.to_ascii_uppercase()
        } else {
            letter
        })
    }
}

fn normalize_shortcut_char(c: char) -> char {
    // Prefer the live Windows layout: it also covers phonetic Cyrillic layouts
    // where the letter does not sit on the usual ЙЦУКЕН key.
    #[cfg(windows)]
    if !c.is_ascii() {
        if let Some(mapped) = windows_shortcut(c) {
            return mapped;
        }
    }
    if let Some(mapped) = cyrillic_shortcut(c) {
        return mapped;
    }
    c
}

/// Translate a key press into the Latin shortcut it represents on the
/// physical keyboard. Prompt text is left untouched; this is only used to
/// decide which action a key triggers.
fn normalize_shortcut(code: KeyCode) -> KeyCode {
    match code {
        KeyCode::Char(c) => KeyCode::Char(normalize_shortcut_char(c)),
        other => other,
    }
}

fn run_loop(
    terminal: &mut ratatui::Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    rx: &mpsc::Receiver<()>,
) -> crate::error::Result<()> {
    loop {
        while rx.try_recv().is_ok() {
            app.reload_config();
        }
        if let Some(at) = app.status_at {
            if at.elapsed() > Duration::from_secs(4) {
                app.status_msg.clear();
                app.status_at = None;
            }
        }

        terminal
            .draw(|f| render(f, app))
            .map_err(crate::error::Error::Io)?;

        if !event::poll(Duration::from_millis(200)).map_err(crate::error::Error::Io)? {
            continue;
        }
        let ev = event::read().map_err(crate::error::Error::Io)?;
        let Event::Key(key) = ev else { continue };
        if key.kind != KeyEventKind::Press {
            continue;
        }

        let shortcut = normalize_shortcut(key.code);

        if app.show_help {
            match shortcut {
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter => app.show_help = false,
                KeyCode::Char('q') => break,
                _ => {}
            }
            continue;
        }

        if app.prompt.is_some() {
            if shortcut == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                app.prompt = None;
            } else {
                match key.code {
                    KeyCode::Esc => app.prompt = None,
                    KeyCode::Enter => app.submit_prompt(),
                    KeyCode::Backspace => {
                        if let Some(prompt) = app.prompt.as_mut() {
                            prompt.value.pop();
                        }
                    }
                    KeyCode::Char(c) => {
                        if let Some(prompt) = app.prompt.as_mut() {
                            prompt.value.push(c);
                        }
                    }
                    _ => {}
                }
            }
            continue;
        }

        if shortcut == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            break;
        }

        match shortcut {
            KeyCode::Char('q') | KeyCode::Esc => break,
            KeyCode::Char('r') => app.refresh(),
            KeyCode::Char('a') => app.add_all(),
            KeyCode::Char('c') => app.start_prompt(PromptKind::Commit),
            KeyCode::Char('b') => app.start_prompt(PromptKind::Branch),
            KeyCode::Char('?') => app.show_help = true,
            KeyCode::Tab => {
                app.tab = app.tab.next();
                app.scroll = 0;
            }
            KeyCode::BackTab => {
                app.tab = app.tab.prev();
                app.scroll = 0;
            }
            KeyCode::Char('h') | KeyCode::Left => {
                app.tab = app.tab.prev();
                app.scroll = 0;
            }
            KeyCode::Char('l') | KeyCode::Right => {
                app.tab = app.tab.next();
                app.scroll = 0;
            }
            KeyCode::Char('1') => {
                app.tab = Tab::Status;
                app.scroll = 0;
            }
            KeyCode::Char('2') => {
                app.tab = Tab::Log;
                app.scroll = 0;
            }
            KeyCode::Char('3') => {
                app.tab = Tab::Branches;
                app.scroll = 0;
            }
            KeyCode::Char('4') => {
                app.tab = Tab::Files;
                app.scroll = 0;
            }
            KeyCode::Char('j') | KeyCode::Down => app.scroll_down(),
            KeyCode::Char('k') | KeyCode::Up => app.scroll_up(),
            KeyCode::Char('g') => app.scroll = 0,
            KeyCode::Char('G') => app.scroll = app.content_len().saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

fn render(f: &mut Frame, app: &App) {
    let theme = Theme::from_config(&app.cfg);
    let area = f.area();
    f.render_widget(Block::default().style(Style::default().bg(theme.bg)), area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(3),
        ])
        .split(area);

    render_header(f, chunks[0], app, &theme);
    render_tabs(f, chunks[1], app, &theme);
    render_body(f, chunks[2], app, &theme);
    render_footer(f, chunks[3], app, &theme);

    if app.prompt.is_some() {
        render_prompt(f, area, app, &theme);
    }
    if app.show_help {
        render_help(f, area, app, &theme);
    }
}

fn render_prompt(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let t = text(app.locale);
    let Some(prompt) = &app.prompt else { return };
    let title = match prompt.kind {
        PromptKind::Commit => t.prompt_commit,
        PromptKind::Branch => t.prompt_branch,
    };
    let popup = centered_rect(60, 20, area);
    f.render_widget(Clear, popup);
    let body = format!("> {}\n\nEnter — OK   Esc — cancel", prompt.value);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.accent))
        .title(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(theme.panel_alt));
    let p = Paragraph::new(body)
        .block(block)
        .style(Style::default().fg(theme.text))
        .wrap(Wrap { trim: false });
    f.render_widget(p, popup);
}

fn render_header(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let t = text(app.locale);
    let repo = app
        .repo_root
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| t.no_repo.to_string());
    let branch = if app.current_branch.is_empty() {
        "-"
    } else {
        &app.current_branch
    };
    let line = Line::from(vec![
        Span::styled(
            format!(" {} ", t.app),
            Style::default()
                .fg(theme.bg)
                .bg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(format!("{}: ", t.repo), Style::default().fg(theme.muted)),
        Span::styled(repo, Style::default().fg(theme.text)),
        Span::raw("  "),
        Span::styled(format!("{}: ", t.branch), Style::default().fg(theme.muted)),
        Span::styled(
            branch,
            Style::default().fg(theme.good).add_modifier(Modifier::BOLD),
        ),
    ]);
    let p = Paragraph::new(line).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .style(Style::default().bg(theme.panel)),
    );
    f.render_widget(p, area);
}

fn render_tabs(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let t = text(app.locale);
    let titles = [
        format!("1 {}", t.status),
        format!("2 {}", t.log),
        format!("3 {}", t.branches),
        format!("4 {}", t.files),
    ];
    let tabs = Tabs::new(titles)
        .select(app.tab.index())
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.border))
                .style(Style::default().bg(theme.panel)),
        )
        .style(Style::default().fg(theme.muted))
        .highlight_style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        );
    f.render_widget(tabs, area);
}

fn render_footer(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let t = text(app.locale);
    let reload = if GlobalConfig::path().map(|p| p.exists()).unwrap_or(false) {
        t.on
    } else {
        t.off
    };
    // The status line comes first: it is the one thing users must see after an
    // action, and a long config path used to push it off the right edge.
    let mut spans = Vec::new();
    if !app.status_msg.is_empty() {
        spans.push(Span::styled(
            app.status_msg.clone(),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw("   "));
    }
    spans.extend([
        Span::styled(format!("{}  ", t.quit), Style::default().fg(theme.muted)),
        Span::styled(format!("{}  ", t.refresh), Style::default().fg(theme.muted)),
        Span::styled(
            format!("{}  ", t.add_action),
            Style::default().fg(theme.muted),
        ),
        Span::styled(
            format!("{}  ", t.commit_action),
            Style::default().fg(theme.muted),
        ),
        Span::styled(
            format!("{}  ", t.branch_action),
            Style::default().fg(theme.muted),
        ),
        Span::styled(format!("{}  ", t.help), Style::default().fg(theme.muted)),
        Span::styled(
            format!("{}: {}", t.live_reload, reload),
            Style::default().fg(theme.muted),
        ),
    ]);
    let p = Paragraph::new(Line::from(spans)).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .style(Style::default().bg(theme.panel)),
    );
    f.render_widget(p, area);
}

fn render_body(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    match app.tab {
        Tab::Status => render_status(f, area, app, theme),
        Tab::Log => render_log(f, area, app, theme),
        Tab::Branches => render_branches(f, area, app, theme),
        Tab::Files => render_files(f, area, app, theme),
    }
}

fn render_status(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let t = text(app.locale);
    let mut lines: Vec<Line> = Vec::new();
    if let Some(err) = &app.load_error {
        lines.push(Line::from(Span::styled(
            err.clone(),
            Style::default().fg(theme.bad),
        )));
    } else if let Some(s) = &app.status {
        if !s.conflicts.is_empty() {
            lines.push(Line::from(Span::styled(
                t.conflicts,
                Style::default().fg(theme.bad).add_modifier(Modifier::BOLD),
            )));
            for c in &s.conflicts {
                lines.push(Line::from(Span::styled(
                    format!("  ! {}", c.path),
                    Style::default().fg(theme.bad),
                )));
            }
            lines.push(Line::from(""));
        }
        if !s.staged.is_empty() {
            lines.push(Line::from(Span::styled(
                t.staged,
                Style::default().fg(theme.good).add_modifier(Modifier::BOLD),
            )));
            for c in &s.staged {
                lines.push(Line::from(Span::styled(
                    format!("  + {} ({})", c.path, change_kind(c.kind, app.locale)),
                    Style::default().fg(theme.text),
                )));
            }
            lines.push(Line::from(""));
        }
        if !s.unstaged.is_empty() {
            lines.push(Line::from(Span::styled(
                t.unstaged,
                Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
            )));
            for c in &s.unstaged {
                lines.push(Line::from(Span::styled(
                    format!("  ~ {} ({})", c.path, change_kind(c.kind, app.locale)),
                    Style::default().fg(theme.text),
                )));
            }
            lines.push(Line::from(""));
        }
        if !s.untracked.is_empty() {
            lines.push(Line::from(Span::styled(
                t.untracked,
                Style::default()
                    .fg(theme.muted)
                    .add_modifier(Modifier::BOLD),
            )));
            for p in &s.untracked {
                lines.push(Line::from(Span::styled(
                    format!("  ? {p}"),
                    Style::default().fg(theme.muted),
                )));
            }
        }
        if lines.is_empty() {
            lines.push(Line::from(Span::styled(
                t.clean,
                Style::default().fg(theme.good),
            )));
        }
    } else {
        lines.push(Line::from(Span::styled(
            t.no_repo,
            Style::default().fg(theme.muted),
        )));
    }
    render_scrolled_lines(f, area, t.status, lines, app.scroll, theme);
}

fn render_log(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let t = text(app.locale);
    let items: Vec<ListItem> = if app.commits.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            t.no_commits,
            Style::default().fg(theme.muted),
        )))]
    } else {
        app.commits
            .iter()
            .map(|c| {
                let id = hash::to_hex(&c.id[..8.min(c.id.len())]);
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("{id} "),
                        Style::default()
                            .fg(theme.accent)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("{} ", c.created_at),
                        Style::default().fg(theme.muted),
                    ),
                    Span::styled(c.author.clone(), Style::default().fg(theme.good)),
                    Span::raw("  "),
                    Span::styled(c.message.clone(), Style::default().fg(theme.text)),
                ]))
            })
            .collect()
    };
    render_scrolled_list(f, area, t.log, items, app.scroll, theme);
}

fn render_branches(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let t = text(app.locale);
    let items: Vec<ListItem> = if app.branches.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            t.no_branches,
            Style::default().fg(theme.muted),
        )))]
    } else {
        app.branches
            .iter()
            .map(|(name, id)| {
                let current = name == &app.current_branch;
                let marker = if current { "* " } else { "  " };
                let short = hash::to_hex(&id[..8.min(id.len())]);
                let style = if current {
                    Style::default().fg(theme.good).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.text)
                };
                ListItem::new(Line::from(vec![
                    Span::styled(marker, Style::default().fg(theme.accent)),
                    Span::styled(name.clone(), style),
                    Span::raw("  "),
                    Span::styled(short, Style::default().fg(theme.muted)),
                ]))
            })
            .collect()
    };
    render_scrolled_list(f, area, t.branches, items, app.scroll, theme);
}

fn render_files(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let t = text(app.locale);
    let items: Vec<ListItem> = if app.files.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            t.no_files,
            Style::default().fg(theme.muted),
        )))]
    } else {
        app.files
            .iter()
            .map(|e| {
                let id = e
                    .file_id
                    .as_ref()
                    .map(|h| hash::to_hex(&h[..8.min(h.len())]))
                    .unwrap_or_else(|| "--------".to_string());
                ListItem::new(Line::from(vec![
                    Span::styled(format!("{:04o} ", e.mode), Style::default().fg(theme.muted)),
                    Span::styled(format!("{:<7} ", e.kind), Style::default().fg(theme.accent)),
                    Span::styled(format!("{id} "), Style::default().fg(theme.muted)),
                    Span::styled(e.path.display(), Style::default().fg(theme.text)),
                ]))
            })
            .collect()
    };
    render_scrolled_list(f, area, t.files, items, app.scroll, theme);
}

fn render_scrolled_list(
    f: &mut Frame,
    area: Rect,
    title: &str,
    items: Vec<ListItem>,
    scroll: usize,
    theme: &Theme,
) {
    let visible = area.height.saturating_sub(2) as usize;
    let start = scroll.min(items.len().saturating_sub(1));
    let end = (start + visible.max(1)).min(items.len());
    let slice = if items.is_empty() {
        items
    } else {
        items[start..end].to_vec()
    };
    let list = List::new(slice).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .title(Span::styled(
                format!(" {title} "),
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ))
            .style(Style::default().bg(theme.panel)),
    );
    f.render_widget(list, area);
}

fn render_scrolled_lines(
    f: &mut Frame,
    area: Rect,
    title: &str,
    lines: Vec<Line>,
    scroll: usize,
    theme: &Theme,
) {
    let visible = area.height.saturating_sub(2) as usize;
    let start = scroll.min(lines.len().saturating_sub(1));
    let end = (start + visible.max(1)).min(lines.len());
    let slice = if lines.is_empty() {
        Vec::new()
    } else {
        lines[start..end].to_vec()
    };
    let p = Paragraph::new(slice)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.border))
                .title(Span::styled(
                    format!(" {title} "),
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ))
                .style(Style::default().bg(theme.panel)),
        )
        .wrap(Wrap { trim: false });
    f.render_widget(p, area);
}

fn render_help(f: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let t = text(app.locale);
    let popup = centered_rect(70, 60, area);
    f.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.accent))
        .title(Span::styled(
            format!(" {} ", t.help_title),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(theme.panel_alt));
    let p = Paragraph::new(t.help_body)
        .block(block)
        .style(Style::default().fg(theme.text))
        .alignment(Alignment::Left)
        .wrap(Wrap { trim: false });
    f.render_widget(p, popup);
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn app(locale: Locale) -> App {
        App {
            tab: Tab::Status,
            scroll: 0,
            status_msg: String::new(),
            status_at: None,
            show_help: false,
            prompt: None,
            cfg: GlobalConfig::default(),
            locale,
            repo_root: None,
            repo: None,
            status: None,
            commits: Vec::new(),
            branches: Vec::new(),
            files: Vec::new(),
            current_branch: "-".to_string(),
            load_error: None,
        }
    }

    fn app_in(locale: Locale, path: &Path) -> App {
        let mut app = app(locale);
        app.reload_repo(path);
        app
    }

    fn screen(app: &App) -> String {
        let backend = TestBackend::new(120, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        let area = buffer.area;
        let mut out = String::new();
        for y in 0..area.height {
            for x in 0..area.width {
                out.push_str(buffer.cell((x, y)).map(|cell| cell.symbol()).unwrap_or(" "));
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn renders_every_tab_without_a_repository() {
        let mut app = app(Locale::En);
        app.load_error = Some("no repo".to_string());
        for tab in [Tab::Status, Tab::Log, Tab::Branches, Tab::Files] {
            app.tab = tab;
            let screen = screen(&app);
            assert!(screen.contains("Status"));
            assert!(screen.contains("live reload"));
            assert!(screen.contains("add all"));
        }
    }

    #[test]
    fn renders_empty_repository_states() {
        let dir = tempfile::tempdir().unwrap();
        Repo::init(dir.path()).unwrap();
        let mut app = app_in(Locale::En, dir.path());
        assert!(app.repo.is_some());

        app.tab = Tab::Status;
        assert!(screen(&app).contains("Working tree clean"));
        app.tab = Tab::Log;
        assert!(screen(&app).contains("No commits yet"));
        app.tab = Tab::Branches;
        assert!(screen(&app).contains("No branches found"));
        app.tab = Tab::Files;
        assert!(screen(&app).contains("Index is empty"));
    }

    #[test]
    fn renders_russian_labels() {
        let app = app(Locale::Ru);
        let screen = screen(&app);
        assert!(screen.contains("Статус"));
        assert!(screen.contains("Репозиторий"));
        assert!(screen.contains("выход"));
    }

    #[test]
    fn renders_help_and_prompt_overlays() {
        let mut app = app(Locale::En);
        app.show_help = true;
        let screen = self::screen(&app);
        assert!(screen.contains("Keys"));
        assert!(screen.contains("TUI reads"));

        app.show_help = false;
        app.prompt = Some(Prompt {
            kind: PromptKind::Branch,
            value: "feature".to_string(),
        });
        let screen = self::screen(&app);
        assert!(screen.contains("New branch name"));
        assert!(screen.contains("feature"));
    }

    #[test]
    fn status_message_is_not_pushed_off_screen() {
        let mut app = app(Locale::En);
        app.status_msg = "Committed deadbeef".to_string();
        let screen = screen(&app);
        assert!(screen.contains("Committed deadbeef"));
    }

    #[test]
    fn renders_light_theme() {
        let mut app = app(Locale::En);
        app.cfg.ui.theme = "volt-light".to_string();
        assert!(screen(&app).contains("Status"));
    }

    #[test]
    fn shortcuts_survive_russian_layout() {
        let cases = [
            ('ф', 'a'),
            ('с', 'c'),
            ('и', 'b'),
            ('к', 'r'),
            ('п', 'g'),
            ('П', 'G'),
            ('й', 'q'),
            ('р', 'h'),
            ('о', 'j'),
            ('л', 'k'),
            ('я', 'z'),
            ('?', '?'),
        ];
        for (input, expected) in cases {
            assert_eq!(
                normalize_shortcut_char(input),
                expected,
                "layout shortcut for {input:?}"
            );
        }
    }

    #[test]
    fn normalizes_full_key_codes_not_prompt_text() {
        assert_eq!(normalize_shortcut(KeyCode::Char('с')), KeyCode::Char('c'));
        assert_eq!(normalize_shortcut(KeyCode::Enter), KeyCode::Enter);
        assert_eq!(normalize_shortcut(KeyCode::Char('q')), KeyCode::Char('q'));
    }
}
