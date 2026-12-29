import { describe, expect, it } from 'vitest';
import { emptySettings, type SettingsForm, type SettingsPage } from './api';
import { SettingsState, type SettingsIo } from './state.svelte';

function pageOf(form: SettingsForm, source = 'hotkey: alt+space\n'): SettingsPage {
  return {
    form,
    source,
    problems: [],
    config_dir: '/config',
    os: 'macos',
    readable: true,
    providers: [
      { name: 'claude', label: 'Claude Code', default_model: 'claude-default', agent: true, available: true },
      { name: 'codex', label: 'Codex', default_model: 'codex-default', agent: true, available: true },
      { name: 'fm', label: 'Apple Foundation Models', default_model: 'system', agent: false, available: true },
    ],
    translators: [
      { name: 'anthropic', label: 'Anthropic API', default_model: 'api-default', available: true },
      { name: 'claude', label: 'Claude Code', default_model: 'api-default', available: true },
      { name: 'codex', label: 'Codex', default_model: 'codex-default', available: true },
      { name: 'script', label: 'Shell script', default_model: '', available: true },
    ],
    languages: [],
    chat_directory: '/state/chat',
    send_to_defaults: [],
  };
}

function loadedForm(): SettingsForm {
  return {
    ...emptySettings(),
    hotkey: 'alt+space',
    quick_chat: {
      enabled: true,
      modifier: 'meta',
      provider: 'claude',
      model: 'claude-default',
      directory: '',
      inherit: false,
      sandbox: true,
    },
  };
}

/** Stands in for the Rust side: one file, whose form is what was saved last. */
function setup() {
  const file = { page: pageOf(loadedForm()) };
  const saves: { form: SettingsForm; base: string }[] = [];
  let refuse: string[] | null = null;
  const io: SettingsIo = {
    page: async () => structuredClone(file.page),
    save: async (form, base) => {
      if (refuse) throw refuse;
      saves.push({ form: structuredClone(form), base });
      file.page = pageOf(structuredClone(form), `${base}# saved\n`);
      return structuredClone(file.page);
    },
    saveSource: async (source) => {
      file.page = pageOf(file.page.form, source);
      return structuredClone(file.page);
    },
  };
  return {
    settings: new SettingsState(io),
    file,
    saves,
    refuseWith: (problems: string[]) => (refuse = problems),
  };
}

describe('SettingsState', () => {
  it('is not dirty when loaded, and an edit on any pane makes the one file dirty', async () => {
    // Arrange
    const { settings } = setup();
    await settings.load();
    const clean = settings.dirty;

    // Act: the kind of edit the Quick translation pane makes.
    settings.form.quick_translate.enabled = true;

    // Assert
    expect(clean).toBe(false);
    expect(settings.dirty).toBe(true);
    expect(settings.page?.form.quick_translate.enabled).toBe(false);
  });

  it('saves the whole form with the text it was loaded from, and is clean afterwards', async () => {
    // Arrange
    const { settings, saves } = setup();
    await settings.load();
    settings.form.opacity = 80;
    settings.form.quick_chat.inherit = true;

    // Act
    await settings.save();

    // Assert
    expect(saves).toHaveLength(1);
    expect(saves[0].base).toBe('hotkey: alt+space\n');
    expect(saves[0].form.opacity).toBe(80);
    expect(saves[0].form.quick_chat.inherit).toBe(true);
    expect(settings.dirty).toBe(false);
    expect(settings.status).toBe('Saved.');
    expect(settings.page?.source).toBe('hotkey: alt+space\n# saved\n');
  });

  it('keeps the edits and lists the problems when a save is refused', async () => {
    // Arrange
    const { settings, refuseWith } = setup();
    await settings.load();
    settings.form.quick_chat.model = '';
    refuseWith(['`quick_chat.model` must not be empty']);

    // Act
    await settings.save();

    // Assert
    expect(settings.problems).toEqual(['`quick_chat.model` must not be empty']);
    expect(settings.form.quick_chat.model).toBe('');
    expect(settings.dirty).toBe(true);
    expect(settings.status).toBe('');
    expect(settings.saving).toBe(false);
  });

  it('reloads on a change on disk when nothing is edited, and keeps unsaved edits otherwise', async () => {
    // Arrange
    const { settings, file } = setup();
    await settings.load();
    const changed = loadedForm();
    changed.opacity = 50;
    file.page = pageOf(changed, 'window:\n  opacity: 50\n');

    // Act: first with nothing edited, then with an edit.
    settings.changedOnDisk();
    await Promise.resolve();
    await Promise.resolve();
    const reloaded = settings.form.opacity;
    settings.form.opacity = 70;
    changed.opacity = 60;
    file.page = pageOf(changed, 'window:\n  opacity: 60\n');
    settings.changedOnDisk();
    await Promise.resolve();
    await Promise.resolve();

    // Assert
    expect(reloaded).toBe(50);
    expect(settings.form.opacity).toBe(70);
    expect(settings.changedWhileEditing).toBe(true);
  });

  it('drops a background reload that an edit overtook', async () => {
    // Arrange
    const { settings } = setup();
    await settings.load();

    // Act: the reload is under way when the user types.
    const reload = settings.load(true);
    settings.form.hotkey = 'ctrl+space';
    await reload;

    // Assert
    expect(settings.form.hotkey).toBe('ctrl+space');
  });

  it('warns when both quick features are on with the same key', async () => {
    // Arrange
    const { settings } = setup();
    await settings.load();
    settings.form.quick_translate.modifier = 'meta';
    const translateOff = settings.sameModifier;

    // Act
    settings.form.quick_translate.enabled = true;

    // Assert
    expect(translateOff).toBe(false);
    expect(settings.sameModifier).toBe(true);
  });

  it('warns when one way of holding the keys would start both quick features, and not when the sides differ', async () => {
    // Arrange
    const { settings } = setup();
    await settings.load();
    settings.form.quick_translate.enabled = true;
    const overlapping = (translate: string, chat: string) => {
      settings.form.quick_translate.modifier = translate;
      settings.form.quick_chat.modifier = chat;
      return settings.sameModifier;
    };

    // Act / Assert
    expect(overlapping('right-alt', 'alt')).toBe(true);
    expect(overlapping('shift+meta', 'shift+left-meta')).toBe(true);
    expect(overlapping('right-alt', 'left-alt')).toBe(false);
    expect(overlapping('alt', 'alt+shift')).toBe(false);
    // Nothing chosen yet for one of them: the save says so; there is no overlap to warn about.
    expect(overlapping('', 'meta')).toBe(false);
  });

  it("moves the translation model with the translator unless it was chosen, and a script has none", async () => {
    // Arrange
    const { settings } = setup();
    await settings.load();
    const translate = settings.form.quick_translate;
    translate.model = 'api-default';

    // Act / Assert: at the default, it follows; a script has no model; coming back takes the default again.
    settings.setTranslator('codex');
    expect([translate.provider, translate.model]).toEqual(['codex', 'codex-default']);
    settings.setTranslator('script');
    expect([translate.provider, translate.model]).toEqual(['script', '']);
    settings.setTranslator('claude');
    expect([translate.provider, translate.model]).toEqual(['claude', 'api-default']);
    // A model the user chose stays, whatever the translator.
    translate.model = 'my-model';
    settings.setTranslator('codex');
    expect([translate.provider, translate.model]).toEqual(['codex', 'my-model']);
  });

  it("moves a model at its agent's default to the new agent's default, and leaves a chosen model alone", async () => {
    // Arrange
    const { settings } = setup();
    await settings.load();

    // Act
    settings.setProvider('codex');
    const followed = settings.form.quick_chat.model;
    settings.form.quick_chat.model = 'my-model';
    settings.setProvider('claude');

    // Assert
    expect(followed).toBe('codex-default');
    expect(settings.form.quick_chat.model).toBe('my-model');
    expect(settings.form.quick_chat.provider).toBe('claude');
  });

  it('cannot save an empty launcher hotkey from the form', async () => {
    // Arrange
    const { settings } = setup();
    await settings.load();

    // Act
    settings.form.hotkey = '';

    // Assert
    expect(settings.dirty).toBe(true);
    expect(settings.canSave).toBe(false);
  });
});
