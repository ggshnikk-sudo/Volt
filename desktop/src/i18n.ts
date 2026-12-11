import type { Locale } from "./types";

export interface Messages {
  // Shell
  navRepository: string;
  navApp: string;
  navChanges: string;
  navHistory: string;
  navBranches: string;
  navFiles: string;
  navSettings: string;
  noRepo: string;
  noRepoHint: string;
  openRepo: string;
  openRepoTitle: string;
  newRepo: string;
  newRepoTitle: string;
  reopenFailed: string;
  refresh: string;
  closeRepo: string;
  working: string;
  noCommits: string;
  branch: string;
  head: string;
  clean: string;
  dirty: string;
  openAnother: string;
  repoFileCount: string;

  // Changes
  changesTitle: string;
  changesHint: string;
  stageAll: string;
  staged: string;
  unstaged: string;
  untracked: string;
  conflicts: string;
  noStaged: string;
  noUnstaged: string;
  noUntracked: string;
  cleanTree: string;
  cleanTreeHint: string;
  commitMessage: string;
  commitPlaceholder: string;
  commit: string;
  commitHint: string;
  stagedFirst: string;
  events: string;
  conflictTitle: string;
  conflictHint: string;
  mergeReadyTitle: string;
  mergeReadyHint: string;
  takeOurs: string;
  takeTheirs: string;
  continueMerge: string;
  abortMerge: string;

  // History
  historyTitle: string;
  historyHint: string;
  noCommitsYet: string;
  noCommitsHint: string;
  selectCommit: string;
  selectCommitHint: string;
  filesInCommit: string;
  noFileChanges: string;
  author: string;
  date: string;
  commitId: string;
  parents: string;

  // Branches and tags
  branchesTitle: string;
  branchesHint: string;
  current: string;
  checkout: string;
  delete: string;
  createBranch: string;
  branchNamePlaceholder: string;
  create: string;
  tagsTitle: string;
  tagsHint: string;
  noTags: string;
  tagNamePlaceholder: string;
  tagMessagePlaceholder: string;
  createTag: string;
  annotated: string;
  lightweight: string;
  mergeTitle: string;
  mergeHint: string;
  merge: string;
  mergeInto: string;

  // Files
  filesTitle: string;
  filesHint: string;
  scopeRepo: string;
  scopeWorktree: string;
  filterPlaceholder: string;
  noFiles: string;
  noFilesHint: string;
  noMatches: string;
  deletedFromDisk: string;
  fromRepository: string;
  binaryFile: string;
  truncatedText: string;
  symlinkTarget: string;
  gitlinkTarget: string;
  openFile: string;
  revealFile: string;
  close: string;
  viewerLoading: string;

  // Settings
  settingsTitle: string;
  settingsHint: string;
  interface: string;
  interfaceHint: string;
  language: string;
  english: string;
  russian: string;
  theme: string;
  themeDark: string;
  themeLight: string;
  sounds: string;
  soundsHint: string;
  soundsEnabled: string;
  enabled: string;
  volume: string;
  successSound: string;
  errorSound: string;
  successFile: string;
  errorFile: string;
  filePlaceholder: string;
  storage: string;
  storageHint: string;
  progressEnabled: string;
  runtime: string;
  runtimeHint: string;
  appVersion: string;
  platform: string;
  configFile: string;
  configDir: string;
  state: string;
  stateCustom: string;
  stateDefaults: string;
  reveal: string;
  revealFolder: string;
  copy: string;
  copied: string;
  reload: string;
  reloaded: string;
  save: string;
  saving: string;
  saved: string;
  unsaved: string;
  upToDate: string;
  saveFailed: string;
  loadFailed: string;
  about: string;
  aboutTail: string;
  footerSeparate: string;

  // Change kinds
  kindAdded: string;
  kindUntracked: string;
  kindDeleted: string;
  kindContent: string;
  kindMetadata: string;
  kindType: string;

  // Merge outcomes
  outcomeFastForward: string;
  outcomeUpToDate: string;
  outcomeClean: string;
  outcomeConflicts: string;
  outcomeAborted: string;

  // Messages with placeholders
  stagedResult: string;
  committedResult: string;
  branchCreated: string;
  switchedBranch: string;
  branchDeleted: string;
  tagCreated: string;
  tagDeleted: string;
  mergeResult: string;
  resolvedResult: string;
  abortedResult: string;
  opFailed: string;
  confirmDeleteBranch: string;
  confirmDeleteTag: string;
  confirmAbortMerge: string;
  openFailed: string;
  initFailed: string;
}

const en: Messages = {
  navRepository: "Repository",
  navApp: "Application",
  navChanges: "Changes",
  navHistory: "History",
  navBranches: "Branches",
  navFiles: "Files",
  navSettings: "Settings",
  noRepo: "No repository open",
  noRepoHint:
    "Open a folder that already contains a Volt repository, or create a new one. Files stay readable from history even after you delete them from disk.",
  openRepo: "Open repository",
  openRepoTitle: "Choose a repository folder",
  newRepo: "Create repository",
  newRepoTitle: "Choose an empty folder for the new repository",
  reopenFailed: "Could not open the repository",
  refresh: "Refresh",
  closeRepo: "Close repository",
  working: "Working…",
  noCommits: "No commits yet",
  branch: "Branch",
  head: "HEAD",
  clean: "Clean",
  dirty: "Changes",
  openAnother: "Open another",
  repoFileCount: "{n} files",

  changesTitle: "Changes",
  changesHint: "Stage the working tree, then commit the staged snapshot.",
  stageAll: "Stage all",
  staged: "Staged",
  unstaged: "Unstaged",
  untracked: "Untracked",
  conflicts: "Conflicts",
  noStaged: "Nothing staged",
  noUnstaged: "No tracked changes",
  noUntracked: "No untracked files",
  cleanTree: "Working tree clean",
  cleanTreeHint: "Everything is committed. Stage a change to start the next commit.",
  commitMessage: "Commit message",
  commitPlaceholder: "Describe what changed",
  commit: "Commit staged",
  commitHint: "Only staged files are committed.",
  stagedFirst: "Stage changes before committing.",
  events: "Repository path",
  conflictTitle: "Merge in progress",
  conflictHint:
    "Resolve the listed paths by keeping one side, then continue the merge.",
  mergeReadyTitle: "Merge ready to finish",
  mergeReadyHint: "Every conflict is resolved. Continue to create the merge commit.",
  takeOurs: "Keep ours",
  takeTheirs: "Keep theirs",
  continueMerge: "Continue merge",
  abortMerge: "Abort merge",

  historyTitle: "History",
  historyHint: "Every commit stays readable, including files deleted from disk.",
  noCommitsYet: "No commits yet",
  noCommitsHint: "The first commit appears here after you stage and commit.",
  selectCommit: "Select a commit",
  selectCommitHint: "Pick a commit on the left to see its files.",
  filesInCommit: "Files in commit",
  noFileChanges: "This commit has no file changes",
  author: "Author",
  date: "Date",
  commitId: "Commit",
  parents: "Parents",

  branchesTitle: "Branches",
  branchesHint: "Switch, create and delete branches, or merge one into the current branch.",
  current: "Current",
  checkout: "Checkout",
  delete: "Delete",
  createBranch: "New branch",
  branchNamePlaceholder: "branch-name",
  create: "Create",
  tagsTitle: "Tags",
  tagsHint: "Annotated tags carry a message. Lightweight tags only point at a commit.",
  noTags: "No tags",
  tagNamePlaceholder: "v1.0.0",
  tagMessagePlaceholder: "Optional message, makes the tag annotated",
  createTag: "Create tag",
  annotated: "Annotated",
  lightweight: "Lightweight",
  mergeTitle: "Merge",
  mergeHint: "Merge another branch into the current branch.",
  merge: "Merge",
  mergeInto: "Merge into {branch}",

  filesTitle: "Files",
  filesHint:
    "Browse the committed tree at HEAD or the current index. Files open even when they were deleted from disk.",
  scopeRepo: "Repository (HEAD)",
  scopeWorktree: "Index",
  filterPlaceholder: "Filter by path",
  noFiles: "No files in this tree",
  noFilesHint: "Commit something to fill the repository tree.",
  noMatches: "Nothing matches this filter",
  deletedFromDisk: "Deleted from disk",
  fromRepository: "From repository",
  binaryFile: "Binary file",
  truncatedText: "Preview truncated",
  symlinkTarget: "Symbolic link",
  gitlinkTarget: "Submodule commit",
  openFile: "Open file",
  revealFile: "Show in folder",
  close: "Close",
  viewerLoading: "Loading file…",

  settingsTitle: "Settings",
  settingsHint: "Client preferences and where they are stored on disk.",
  interface: "Interface",
  interfaceHint: "Language and theme apply to this window only.",
  language: "Language",
  english: "English",
  russian: "Русский",
  theme: "Theme",
  themeDark: "Dark",
  themeLight: "Light",
  sounds: "Sounds",
  soundsHint: "Completion and failure cues. Terminal Volt reads the same keys from its own file.",
  soundsEnabled: "Play sounds",
  enabled: "Enabled",
  volume: "Volume",
  successSound: "On success",
  errorSound: "On error",
  successFile: "Custom success WAV",
  errorFile: "Custom error WAV",
  filePlaceholder: "Optional path, empty uses the bundled WAV",
  storage: "Progress",
  storageHint: "Live progress reporting for long running operations.",
  progressEnabled: "Show live progress",
  runtime: "Runtime",
  runtimeHint: "Where this client keeps its settings.",
  appVersion: "Desktop version",
  platform: "Platform",
  configFile: "Settings file",
  configDir: "Settings folder",
  state: "State",
  stateCustom: "Custom settings",
  stateDefaults: "Built-in defaults",
  reveal: "Reveal file",
  revealFolder: "Open folder",
  copy: "Copy",
  copied: "Copied",
  reload: "Reload from disk",
  reloaded: "Settings reloaded from disk",
  save: "Save settings",
  saving: "Saving…",
  saved: "Saved",
  unsaved: "Unsaved changes",
  upToDate: "Everything saved",
  saveFailed: "Could not save settings",
  loadFailed: "Could not load settings",
  about: "Settings live in",
  aboutTail:
    "The terminal client keeps its own config.toml in the same folder, so the two products never overwrite each other.",
  footerSeparate: "Separate config file",

  kindAdded: "added",
  kindUntracked: "new",
  kindDeleted: "deleted",
  kindContent: "content",
  kindMetadata: "metadata",
  kindType: "type",

  outcomeFastForward: "Fast-forward",
  outcomeUpToDate: "Already up to date",
  outcomeClean: "Merged cleanly",
  outcomeConflicts: "Merged with conflicts",
  outcomeAborted: "Merge aborted",

  stagedResult: "Staged {files} file(s), stored {size}, removed {removed}",
  committedResult: "Committed {short} with {n} path(s)",
  branchCreated: "Created {name} at {short}",
  switchedBranch: "Switched to {name}",
  branchDeleted: "Deleted branch {name}",
  tagCreated: "Created tag {name}",
  tagDeleted: "Deleted tag {name}",
  mergeResult: "{outcome}: {source} ({n} path(s))",
  resolvedResult: "Resolved {n} conflict(s)",
  abortedResult: "Merge aborted",
  opFailed: "Operation failed",
  confirmDeleteBranch: "Delete branch {name}?",
  confirmDeleteTag: "Delete tag {name}?",
  confirmAbortMerge: "Abort the merge and restore the previous state?",
  openFailed: "Could not open the repository",
  initFailed: "Could not create the repository",
};

const ru: Messages = {
  navRepository: "Репозиторий",
  navApp: "Приложение",
  navChanges: "Изменения",
  navHistory: "История",
  navBranches: "Ветки",
  navFiles: "Файлы",
  navSettings: "Настройки",
  noRepo: "Репозиторий не открыт",
  noRepoHint:
    "Откройте папку с готовым репозиторием Volt или создайте новый. Файлы остаются читаемыми из истории даже после удаления с диска.",
  openRepo: "Открыть репозиторий",
  openRepoTitle: "Выберите папку репозитория",
  newRepo: "Создать репозиторий",
  newRepoTitle: "Выберите пустую папку для нового репозитория",
  reopenFailed: "Не удалось открыть репозиторий",
  refresh: "Обновить",
  closeRepo: "Закрыть репозиторий",
  working: "Работаю…",
  noCommits: "Коммитов ещё нет",
  branch: "Ветка",
  head: "HEAD",
  clean: "Чисто",
  dirty: "Изменения",
  openAnother: "Открыть другой",
  repoFileCount: "Файлов: {n}",

  changesTitle: "Изменения",
  changesHint: "Проиндексируйте рабочее дерево и зафиксируйте снимок индекса.",
  stageAll: "Индексировать всё",
  staged: "Проиндексировано",
  unstaged: "Не проиндексировано",
  untracked: "Неотслеживаемое",
  conflicts: "Конфликты",
  noStaged: "Ничего не проиндексировано",
  noUnstaged: "Нет изменений отслеживаемых файлов",
  noUntracked: "Нет неотслеживаемых файлов",
  cleanTree: "Рабочее дерево чисто",
  cleanTreeHint: "Всё зафиксировано. Измените файл, чтобы начать следующий коммит.",
  commitMessage: "Сообщение коммита",
  commitPlaceholder: "Опишите изменение",
  commit: "Зафиксировать индекс",
  commitHint: "Фиксируются только проиндексированные файлы.",
  stagedFirst: "Сначала проиндексируйте изменения.",
  events: "Путь репозитория",
  conflictTitle: "Идёт слияние",
  conflictHint:
    "Разрешите перечисленные пути, выбрав одну сторону, затем продолжите слияние.",
  mergeReadyTitle: "Слияние готово к завершению",
  mergeReadyHint: "Все конфликты разрешены. Продолжите, чтобы создать коммит слияния.",
  takeOurs: "Оставить своё",
  takeTheirs: "Оставить чужое",
  continueMerge: "Продолжить слияние",
  abortMerge: "Прервать слияние",

  historyTitle: "История",
  historyHint: "Любой коммит читается целиком, включая файлы, удалённые с диска.",
  noCommitsYet: "Коммитов ещё нет",
  noCommitsHint: "Первый коммит появится здесь после индексации и фиксации.",
  selectCommit: "Выберите коммит",
  selectCommitHint: "Выберите коммит слева, чтобы увидеть его файлы.",
  filesInCommit: "Файлы коммита",
  noFileChanges: "В этом коммите нет изменений файлов",
  author: "Автор",
  date: "Дата",
  commitId: "Коммит",
  parents: "Родители",

  branchesTitle: "Ветки",
  branchesHint: "Переключайтесь, создавайте и удаляйте ветки, сливайте ветку в текущую.",
  current: "Текущая",
  checkout: "Переключиться",
  delete: "Удалить",
  createBranch: "Новая ветка",
  branchNamePlaceholder: "имя-ветки",
  create: "Создать",
  tagsTitle: "Теги",
  tagsHint: "Аннотированные теги несут сообщение. Лёгкие теги просто указывают на коммит.",
  noTags: "Тегов нет",
  tagNamePlaceholder: "v1.0.0",
  tagMessagePlaceholder: "Необязательное сообщение, делает тег аннотированным",
  createTag: "Создать тег",
  annotated: "Аннотированный",
  lightweight: "Лёгкий",
  mergeTitle: "Слияние",
  mergeHint: "Слейте другую ветку в текущую.",
  merge: "Слить",
  mergeInto: "Слить в {branch}",

  filesTitle: "Файлы",
  filesHint:
    "Просматривайте зафиксированное дерево HEAD или текущий индекс. Файлы открываются, даже если удалены с диска.",
  scopeRepo: "Репозиторий (HEAD)",
  scopeWorktree: "Индекс",
  filterPlaceholder: "Фильтр по пути",
  noFiles: "В этом дереве нет файлов",
  noFilesHint: "Зафиксируйте что-нибудь, чтобы заполнить дерево репозитория.",
  noMatches: "Ничего не найдено по фильтру",
  deletedFromDisk: "Удалён с диска",
  fromRepository: "Из репозитория",
  binaryFile: "Двоичный файл",
  truncatedText: "Предпросмотр обрезан",
  symlinkTarget: "Символическая ссылка",
  gitlinkTarget: "Коммит подмодуля",
  openFile: "Открыть файл",
  revealFile: "Показать в папке",
  close: "Закрыть",
  viewerLoading: "Загрузка файла…",

  settingsTitle: "Настройки",
  settingsHint: "Параметры клиента и место их хранения на диске.",
  interface: "Интерфейс",
  interfaceHint: "Язык и тема применяются только к этому окну.",
  language: "Язык",
  english: "English",
  russian: "Русский",
  theme: "Тема",
  themeDark: "Тёмная",
  themeLight: "Светлая",
  sounds: "Звуки",
  soundsHint: "Сигналы завершения и ошибок. Терминальный Volt читает те же ключи из своего файла.",
  soundsEnabled: "Включить звуки",
  enabled: "Включено",
  volume: "Громкость",
  successSound: "При успехе",
  errorSound: "При ошибке",
  successFile: "Свой WAV для успеха",
  errorFile: "Свой WAV для ошибки",
  filePlaceholder: "Необязательный путь; пусто: встроенный WAV",
  storage: "Прогресс",
  storageHint: "Живой прогресс для долгих операций.",
  progressEnabled: "Показывать прогресс",
  runtime: "Среда",
  runtimeHint: "Где этот клиент хранит настройки.",
  appVersion: "Версия desktop",
  platform: "Платформа",
  configFile: "Файл настроек",
  configDir: "Каталог настроек",
  state: "Состояние",
  stateCustom: "Свои настройки",
  stateDefaults: "Встроенные значения",
  reveal: "Показать файл",
  revealFolder: "Открыть каталог",
  copy: "Копировать",
  copied: "Скопировано",
  reload: "Перечитать с диска",
  reloaded: "Настройки перечитаны с диска",
  save: "Сохранить настройки",
  saving: "Сохранение…",
  saved: "Сохранено",
  unsaved: "Есть несохранённые изменения",
  upToDate: "Всё сохранено",
  saveFailed: "Не удалось сохранить настройки",
  loadFailed: "Не удалось загрузить настройки",
  about: "Настройки лежат в",
  aboutTail:
    "Терминальный клиент держит свой config.toml в том же каталоге, поэтому продукты не перезаписывают файлы друг друга.",
  footerSeparate: "Отдельный файл настроек",

  kindAdded: "добавлен",
  kindUntracked: "новый",
  kindDeleted: "удалён",
  kindContent: "содержимое",
  kindMetadata: "метаданные",
  kindType: "тип",

  outcomeFastForward: "Быстрое перематывание",
  outcomeUpToDate: "Уже актуально",
  outcomeClean: "Слито без конфликтов",
  outcomeConflicts: "Слито с конфликтами",
  outcomeAborted: "Слияние прервано",

  stagedResult: "Проиндексировано файлов: {files}, сохранено {size}, удалено {removed}",
  committedResult: "Зафиксирован {short}, путей: {n}",
  branchCreated: "Создана ветка {name} на {short}",
  switchedBranch: "Переключение на {name}",
  branchDeleted: "Ветка {name} удалена",
  tagCreated: "Создан тег {name}",
  tagDeleted: "Тег {name} удалён",
  mergeResult: "{outcome}: {source}, путей: {n}",
  resolvedResult: "Разрешено конфликтов: {n}",
  abortedResult: "Слияние прервано",
  opFailed: "Операция не удалась",
  confirmDeleteBranch: "Удалить ветку {name}?",
  confirmDeleteTag: "Удалить тег {name}?",
  confirmAbortMerge: "Прервать слияние и вернуть предыдущее состояние?",
  openFailed: "Не удалось открыть репозиторий",
  initFailed: "Не удалось создать репозиторий",
};

export const messages: Record<Locale, Messages> = { en, ru };

export function fill(template: string, values: Record<string, string | number>): string {
  return template.replace(/\{(\w+)\}/g, (match, key: string) =>
    key in values ? String(values[key]) : match,
  );
}
