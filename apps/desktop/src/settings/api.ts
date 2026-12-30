import { invoke } from '@tauri-apps/api/core';
import type { Os } from '../lib/hotkey';

/** `quick_translate`. The fields are kept while it is off, and saved only while it is on. */
export interface QuickTranslateForm {
  enabled: boolean;
  modifier: string;
  languages: [string, string];
  /** `anthropic` / `claude` / `codex` / `fm` / `script`. */
  provider: string;
  /** Empty for a script, which has none. */
  model: string;
  /** Where the API key comes from (`op://…` or `env:NAME`), never the key. Empty: none; only `anthropic` needs one. */
  api_key: string;
  /** The shell command of `script`. Empty: none. */
  run: string;
}

/** `quick_chat`. The fields are kept while it is off, and saved only while it is on. */
export interface QuickChatForm {
  enabled: boolean;
  modifier: string;
  provider: string;
  model: string;
  /** Empty means the default folder. */
  directory: string;
  inherit: boolean;
  /** Claude Code only: whether its shell commands run in its sandbox. */
  sandbox: boolean;
}

/** One destination of `send_to`. The address and the command are both kept; only the chosen kind's is saved. */
export interface SendToForm {
  title: string;
  kind: 'url' | 'run' | 'spotlight';
  url: string;
  run: string;
  /** The keys that send to it with Enter, as the file writes them. Empty: none. */
  modifier: string;
}

export interface SettingsForm {
  hotkey: string;
  display: string;
  opacity: number;
  terminal: string | null;
  quick_translate: QuickTranslateForm;
  quick_chat: QuickChatForm;
  send_to: SendToForm[];
}

export interface ProviderChoice {
  name: string;
  label: string;
  /** The model the file takes for this provider when `quick_chat.model` is not written. */
  default_model: string;
  /** Whether it runs commands and reads files, so the folder and `inherit` mean something for it. */
  agent: boolean;
  /** Whether this OS has it. */
  available: boolean;
}

/** Where the settings window was asked to open. */
export interface SettingsRequest {
  /** The pane to show, or `null` to stay where the window was left. */
  pane: string | null;
  /** Start a new command from this text (which may be empty), or `null` for none. */
  new_command: string | null;
  /** Start a new command that opens this app, or `null` for none. */
  new_app: { title: string; app: string } | null;
  /** Open the command file with this id, or `null` for none. */
  edit_command: string | null;
}

export interface TranslatorChoice {
  name: string;
  label: string;
  /** The model the file takes for this translator when `quick_translate.model` is not written. Empty: it has none. */
  default_model: string;
  /** Whether this OS has it. */
  available: boolean;
}

export interface SettingsPage {
  form: SettingsForm;
  source: string;
  problems: string[];
  config_dir: string;
  os: Os;
  readable: boolean;
  providers: ProviderChoice[];
  translators: TranslatorChoice[];
  /** Language codes shown by name, as `[code, name]`. */
  languages: [string, string][];
  /** Where quick chat runs when no folder is set. */
  chat_directory: string;
  /** The destinations `send_to` has when it is not written. */
  send_to_defaults: SendToForm[];
}

/** Shown until the settings have loaded. */
export const emptySettings = (): SettingsForm => ({
  hotkey: '',
  display: 'cursor',
  opacity: 95,
  terminal: null,
  quick_translate: {
    enabled: false,
    modifier: 'alt',
    languages: ['', ''],
    provider: 'claude',
    model: '',
    api_key: '',
    run: '',
  },
  quick_chat: { enabled: false, modifier: 'meta', provider: 'claude', model: '', directory: '', inherit: false, sandbox: true },
  send_to: [],
});

export interface AboutInfo {
  version: string;
  /** When the app was built, in seconds since 1970 (UTC). */
  built_at: number;
  /** The abbreviation of this machine's time zone at that moment, when the OS has one. */
  zone: string | null;
  repository: string;
}

export interface HotkeyCheck {
  error: string | null;
  warnings: string[];
}

export interface CommandForm {
  title: string;
  enabled: boolean;
  keywords: string[];
  /** In order. A row with a blank name is not saved. */
  /** `raw`: the value is put in as typed, without quoting or percent-encoding. */
  params: { name: string; required: boolean; raw: boolean }[];
  /** Empty means none. */
  help: string;
  help_run: string;
  hotkey: string;
  kind: string;
  url: string;
  app: string;
  args: string[];
  run: string;
  cwd: string;
  env: [string, string][];
  /** `show` / `copy`. Empty means the output is discarded. */
  output: string;
  pin: boolean;
  /** Empty means no icon of its own. */
  icon: string;
  tags: string[];
  os: string[];
}

export interface CommandSummary {
  id: string;
  title: string;
  kind: string;
  keywords: string[];
  hotkey: string | null;
  tags: string[];
  os: string[];
  enabled: boolean;
  broken: boolean;
}

export interface CommandPage {
  id: string;
  form: CommandForm | null;
  source: string;
  problems: string[];
}

export const emptyCommand = (): CommandForm => ({
  title: '',
  enabled: true,
  keywords: [],
  params: [],
  help: '',
  help_run: '',
  hotkey: '',
  kind: 'url',
  url: '',
  app: '',
  args: [],
  run: '',
  cwd: '',
  env: [],
  output: '',
  pin: false,
  icon: '',
  tags: [],
  os: [],
});

/** Errors from these commands are a list of problems. Turn whatever arrives into that shape. */
export function problemsOf(error: unknown): string[] {
  if (Array.isArray(error)) {
    return error.map(String);
  }
  return [String(error)];
}

export const api = {
  settingsPage: () => invoke<SettingsPage>('settings_page'),
  // `base` is the file text the page loaded; the app refuses the save if the file has changed since.
  settingsSave: (form: SettingsForm, base: string) => invoke<SettingsPage>('settings_save', { form, base }),
  settingsSaveSource: (source: string, base: string) =>
    invoke<SettingsPage>('settings_save_source', { source, base }),
  hotkeyCheck: (hotkey: string, launcher: boolean, id: string | null) =>
    invoke<HotkeyCheck>('hotkey_check', { hotkey, launcher, id }),
  commandsList: () => invoke<CommandSummary[]>('commands_list'),
  commandPage: (id: string) => invoke<CommandPage>('command_page', { id }),
  commandPreview: (id: string, form: CommandForm) => invoke<string>('command_preview', { id, form }),
  commandParse: (source: string) => invoke<CommandForm>('command_parse', { source }),
  // Either the form or the YAML being edited.
  commandWarnings: (form: CommandForm | null, source: string | null) =>
    invoke<string[]>('command_warnings', { form, source }),
  // `base` is the file text the page loaded, or `null` for a new command (whose id must be free).
  commandSave: (id: string, form: CommandForm, base: string | null) =>
    invoke<CommandPage>('command_save', { id, form, base }),
  commandSaveSource: (id: string, source: string, base: string | null) =>
    invoke<CommandPage>('command_save_source', { id, source, base }),
  commandDelete: (id: string) => invoke<void>('command_delete', { id }),
  commandSetEnabled: (id: string, enabled: boolean) => invoke<void>('command_set_enabled', { id, enabled }),
  commandTry: (id: string) => invoke<void>('command_try', { id }),
  launchAtLogin: () => invoke<boolean>('launch_at_login'),
  launchAtLoginSet: (enabled: boolean) => invoke<boolean>('launch_at_login_set', { enabled }),
  reveal: (id: string | null) => invoke<void>('reveal', { id }),
  openKeyboardSettings: () => invoke<void>('open_keyboard_settings'),
  /** For each destination as typed, what is allowed but likely a mistake in it. */
  sendToWarnings: (destinations: SendToForm[]) => invoke<string[][]>('send_to_warnings', { destinations }),
  /** Taken: asked again, it is empty until the app has another request. */
  settingsRequest: () => invoke<SettingsRequest>('settings_request'),
  /** The system's folder picker. `null` when it was cancelled. A folder in the home directory comes back as `~/…`. */
  pickFolder: (start: string | null) => invoke<string | null>('pick_folder', { start }),
  aboutInfo: () => invoke<AboutInfo>('about_info'),
  openRepository: () => invoke<void>('open_repository'),
  /** Flintkey's own license followed by THIRD-PARTY-NOTICES.txt, as embedded in this build. */
  thirdPartyNotices: () => invoke<string>('third_party_notices'),
};
