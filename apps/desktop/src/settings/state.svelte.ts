// The state of `settings.yaml` in the settings window. The file is edited on several panes (General, Quick
// translation, Quick chat), but it is one file with one text: they share this form and its Save, so that a save from
// one pane cannot be refused because of, or overwrite, what another pane changed.
import { overlaps, parseModifiers } from '../lib/modifier';
import { api, emptySettings, problemsOf, type SettingsForm, type SettingsPage } from './api';

/** The Rust commands. Replaced in tests. */
export interface SettingsIo {
  page(): Promise<SettingsPage>;
  /** `base` is the file text the page loaded; the app refuses the save if the file has changed since. */
  save(form: SettingsForm, base: string): Promise<SettingsPage>;
  saveSource(source: string, base: string): Promise<SettingsPage>;
}

const rust: SettingsIo = {
  page: api.settingsPage,
  save: api.settingsSave,
  saveSource: api.settingsSaveSource,
};

export class SettingsState {
  /** `null` until the settings have loaded. */
  page = $state<SettingsPage | null>(null);
  form = $state<SettingsForm>(emptySettings());
  /** The file as text, for editing it as YAML. */
  source = $state('');
  editingSource = $state(false);
  problems = $state<string[]>([]);
  status = $state('');
  saving = $state(false);
  /** The files changed on disk while there were unsaved edits. */
  changedWhileEditing = $state(false);

  dirty = $derived(
    this.page !== null &&
      (this.editingSource
        ? this.source !== this.page.source
        : JSON.stringify(this.form) !== JSON.stringify(this.page.form)),
  );

  /**
   * Quick translation and quick chat are both on, and one way of holding the keys would start both (the same keys,
   * or `alt` for one and `right-alt` for the other), which the file does not allow.
   */
  sameModifier = $derived.by(() => {
    if (!this.form.quick_translate.enabled || !this.form.quick_chat.enabled) return false;
    const translate = parseModifiers(this.form.quick_translate.modifier);
    const chat = parseModifiers(this.form.quick_chat.modifier);
    return translate !== null && chat !== null && overlaps(translate, chat);
  });

  canSave = $derived(this.dirty && !this.saving && (this.editingSource || this.form.hotkey !== ''));

  #io: SettingsIo;

  constructor(io: SettingsIo = rust) {
    this.#io = io;
  }

  #show(loaded: SettingsPage) {
    this.changedWhileEditing = false;
    this.page = loaded;
    // A copy all the way down: editing the form must not change what `dirty` compares it with.
    this.form = structuredClone(loaded.form);
    this.source = loaded.source;
    this.problems = loaded.problems;
    // The form would show the last settings that could be read, not what the file says.
    if (!loaded.readable) {
      this.editingSource = true;
    }
  }

  #edits(): string {
    return JSON.stringify([this.form, this.source, this.editingSource]);
  }

  /**
   * `background`: a reload the user did not ask for. Its answer is dropped if the user edited meanwhile, so it
   * never replaces what they typed.
   */
  async load(background = false) {
    const before = this.#edits();
    try {
      const loaded = await this.#io.page();
      if (background && this.#edits() !== before) {
        return;
      }
      this.#show(loaded);
    } catch (error) {
      this.problems = problemsOf(error);
    }
  }

  /** The window was shown again. Unsaved edits are kept. */
  shown() {
    if (!this.dirty) void this.load(true);
  }

  /** The configuration files changed on disk. Unsaved edits are kept, and the change under them is pointed out. */
  changedOnDisk() {
    if (this.dirty) {
      this.changedWhileEditing = true;
    } else {
      void this.load(true);
    }
  }

  async save() {
    this.saving = true;
    this.status = '';
    try {
      const base = this.page?.source ?? '';
      this.#show(
        this.editingSource
          ? await this.#io.saveSource(this.source, base)
          : await this.#io.save($state.snapshot(this.form), base),
      );
      this.status = 'Saved.';
    } catch (error) {
      this.problems = problemsOf(error);
    } finally {
      this.saving = false;
    }
  }

  /** Loads the file again, so a file changed outside the window can be picked up. */
  async revert() {
    this.status = '';
    await this.load();
  }

  /**
   * Chooses what quick translation translates with. A model left at its translator's default follows the
   * translator, as it does in the file when `model` is not written; a script has none.
   */
  setTranslator(name: string) {
    const translate = this.form.quick_translate;
    const defaultOf = (translator: string) =>
      this.page?.translators.find((item) => item.name === translator)?.default_model;
    if (translate.model.trim() === '' || translate.model.trim() === defaultOf(translate.provider)) {
      translate.model = defaultOf(name) ?? translate.model;
    }
    translate.provider = name;
  }

  /**
   * Chooses the agent of quick chat. A model left at its agent's default follows the agent, as it does in the file
   * when `model` is not written.
   */
  setProvider(name: string) {
    const chat = this.form.quick_chat;
    const defaultOf = (provider: string) =>
      this.page?.providers.find((item) => item.name === provider)?.default_model;
    if (chat.model.trim() === '' || chat.model.trim() === defaultOf(chat.provider)) {
      chat.model = defaultOf(name) ?? chat.model;
    }
    chat.provider = name;
  }
}

/** The one settings file of the window. */
export const settings = new SettingsState();
