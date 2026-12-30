<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { onMount, tick, untrack } from 'svelte';
  import { iconLoader, pickIcon, type IconRef, type IconState } from './lib/icons';
  import TypeIcon from './lib/TypeIcon.svelte';
  import { intentFor, moveSelection } from './lib/keys';
  import { latestOnly } from './lib/latest';
  import { isMenuShortcut, menuKey, placeMenu } from './lib/menu';
  import { chatHint, type ChatSettings } from './lib/chat-key';
  import {
    enterFit,
    fit,
    modifierLabel,
    noFlags,
    noneHeld,
    track,
    type Flags,
    type Held,
  } from './lib/modifier';
  import { afterKeyword, completion, hint, missing } from './lib/params';
  import { rowMenu, type Destination, type MenuRow, type RowAction, type RowMenuItem } from './lib/row-menu';
  import { direction, type TranslateSettings, type Translation } from './lib/translate';

  interface Row extends MenuRow {
    id: string;
    title: string;
    hotkey: string | null;
    detail: string;
    /** Pictures to show, best first. When none loads, the row shows the icon of its `kind`. */
    icons: IconRef[];
    /** Whether it has help to show below the input. */
    help: boolean;
  }

  /** The id of the calculator's row (`calc::ID` in the core). */
  const CALC_ID = 'calc:result';

  interface Help {
    text: string | null;
    output: string | null;
    error: string | null;
  }

  interface Refreshed {
    rows: Row[];
    problems: string[];
    /** Quick translation, when the settings turn it on. */
    translate: TranslateSettings | null;
    /** Quick chat, when the settings turn it on. */
    chat: ChatSettings | null;
    /** Where the typed text can be sent. */
    send_to: Destination[];
  }

  /** What a script printed (`output: show`). */
  interface Output {
    id: number;
    /** The command's title. */
    title: string;
    /** Empty when it printed nothing. */
    text: string;
    /** The whole of it, when `text` had to be cut. */
    full: string | null;
  }

  interface View extends Refreshed {
    notices: string[];
    /** What scripts printed since the last time, oldest first. */
    outputs: Output[];
    config_dir: string;
    /** Background opacity in percent. */
    opacity: number;
    showing: number;
    /** A quick translation that finished while the window was hidden (1Password's prompt took the focus). */
    translated: { text: string; result: Translation | null; error: string | null } | null;
  }

  let query = $state('');
  let translateSettings = $state<TranslateSettings | null>(null);
  let chatSettings = $state<ChatSettings | null>(null);
  /** The modifier keys down as of the last key event, and which of each pair (see `track`). */
  let modifierFlags = $state<Flags>(noFlags());
  let modifierSides = $state<Held>(noneHeld());
  /** The quick translation keys are held down: show what Enter with them does. */
  const modifierHeld = $derived(
    translateSettings !== null && fit(translateSettings.modifier, modifierFlags, modifierSides) === 'yes',
  );
  /** The quick chat keys are held down: show what Enter with them does. */
  const chatModifierHeld = $derived(
    chatSettings !== null && fit(chatSettings.modifier, modifierFlags, modifierSides) === 'yes',
  );

  let sendTo = $state<Destination[]>([]);
  /** The destination whose keys are held down: show what Enter with them does. */
  const sendHeld = $derived(
    sendTo.find((destination) => destination.modifier && fit(destination.modifier, modifierFlags, modifierSides) === 'yes'),
  );

  function releaseModifiers() {
    modifierFlags = noFlags();
    modifierSides = noneHeld();
  }

  function followModifiers(event: KeyboardEvent) {
    modifierFlags = {
      altKey: event.altKey,
      ctrlKey: event.ctrlKey,
      shiftKey: event.shiftKey,
      metaKey: event.metaKey,
    };
    modifierSides = track(modifierSides, event);
  }
  /** The last quick translation asked for, and the text it is for. Shown while the input still says that text. */
  let translation = $state<{ text: string; loading: boolean; result: Translation | null; error: string | null } | null>(
    null,
  );
  const shownTranslation = $derived(translation && translation.text === query ? translation : null);
  const mac = navigator.userAgent.includes('Mac');
  let speaking = $state(false);
  /** Numbers each translation request, so only the answer to the latest one is shown. */
  let translations = 0;
  let rows = $state<Row[]>([]);
  let selected = $state(0);
  /** Failures from while the window was hidden, then the problems in the configuration. */
  let notices = $state<string[]>([]);
  let configProblems = $state<string[]>([]);
  const problems = $derived([...notices, ...configProblems]);
  let configDir = $state('');
  let opacity = $state(95);
  let input: HTMLInputElement | undefined = $state();
  let list: HTMLUListElement | undefined = $state();
  /** Image URL (or `failed`) by icon, filled in as icons arrive. */
  let iconStates = $state<Record<string, IconState>>({});
  /** While an input method is composing, the bound text lags behind what is shown, so the hint is hidden. */
  let composing = $state(false);
  /** Enter was pressed while a required value was missing. Cleared by typing. */
  let blocked = $state(false);

  /** What scripts printed, newest first, until the window hides. */
  let outputs = $state<Output[]>([]);
  /**
   * Enter copies the newest output rather than running the selected row: it came while nothing was typed, and the
   * user has neither typed nor moved in the list since. Output that arrives while the launcher is in use must not
   * change what Enter does.
   */
  let outputFirst = $state(false);
  /** The user has typed or moved in the list since the window appeared. */
  let used = false;
  /** The selected row was moved to, in the list for the text typed now. */
  let moved = false;
  const copiesOutput = $derived(outputFirst && query === '' && outputs[0]?.text !== undefined && outputs[0].text !== '');

  function copyOutput(output: Output) {
    invoke('copy_text', { text: output.full ?? output.text, showing });
  }

  /** Where the pointer was last seen in this showing. */
  let pointer: { x: number; y: number } | null = null;

  /**
   * The pointer selects the row under it. The page also gets this event when rows move under a resting pointer (the
   * window appears, output takes room above them): that is not the user choosing a row. Nor can the first event of a
   * showing be told from that; a pointer that really moves sends another at once.
   */
  function point(event: MouseEvent, index: number) {
    const last = pointer;
    pointer = { x: event.screenX, y: event.screenY };
    if (!last || (last.x === pointer.x && last.y === pointer.y)) return;
    choose(index);
  }

  /** The user went to a row: Enter runs it, and it stays selected when the list is read again. */
  function choose(index: number) {
    selected = index;
    outputFirst = false;
    used = true;
    moved = true;
  }

  const current = $derived<Row | undefined>(rows[selected]);

  /**
   * The menu of a row, opened with a right click or with ⌘K (Ctrl+K). Keys move in it while it is open. Its items act
   * on the row it was opened on (by id), so a list that changes meanwhile does not move them to another row.
   */
  let menu = $state<{
    row: Row;
    x: number;
    y: number;
    /** Where the menu ends when there is no room for it below `y`. */
    above: number;
    items: RowMenuItem[];
    /** The index of the first item that sends what is typed. */
    sendFrom: number;
    active: number;
  } | null>(null);
  let menuElement: HTMLElement | undefined = $state();
  let menuWidth = $state(0);
  let menuHeight = $state(0);
  const menuPlace = $derived(
    menu ? placeMenu(menu.x, menu.y, menuWidth, menuHeight, window.innerWidth, window.innerHeight, menu.above) : null,
  );

  function openMenu(row: Row, place: { x: number; y: number; above: number }, active: number) {
    menuComing = null;
    const { row: own, send } = rowMenu(row, query, sendTo, mac);
    menu = { row, ...place, items: [...own, ...send], sendFrom: own.length, active };
  }

  function onContextMenu(event: MouseEvent, row: Row, index: number) {
    event.preventDefault();
    choose(index);
    openMenu(row, { x: event.clientX, y: event.clientY, above: event.clientY }, -1);
  }

  /** Set from ⌘K until its menu is there, which waits for the list to catch up with the typing: that request. */
  let menuComing: object | null = null;

  /** Opens the menu of the selected row, under it. Like Enter, not on a row of the list for an earlier text. */
  async function openSelectedMenu() {
    const pressedIn = showing;
    const request = (menuComing = {});
    await results.settled();
    // The list may have been replaced just now.
    await tick();
    // Something else came first: the menu was closed again, a right click opened one, the text changed.
    if (menuComing !== request) return;
    menuComing = null;
    const row = rows[selected];
    const item = list?.children[selected];
    if (!row || !item || pressedIn !== showing) return;
    choose(selected);
    item.scrollIntoView({ block: 'nearest' });
    const { left, top, bottom } = item.getBoundingClientRect();
    openMenu(row, { x: left + 56, y: bottom, above: top }, 0);
  }

  $effect(() => {
    if (menu && menu.active >= 0) {
      menuElement?.querySelectorAll('[role=menuitem]')[menu.active]?.scrollIntoView({ block: 'nearest' });
    }
  });

  function pick(item: RowMenuItem) {
    const row = menu?.row;
    menu = null;
    if (row) act(row, item.action);
  }

  function act(row: Row, action: RowAction) {
    const asked = (request: Promise<unknown>) =>
      request.catch((error) => {
        notices = [String(error)];
      });
    switch (action.kind) {
      case 'run':
        return run(row);
      case 'send':
        return send(action.to);
      case 'edit':
        return asked(invoke('edit_command', { id: row.id }));
      case 'copy-url':
        return asked(invoke('copy_url', { id: row.id, showing, query }));
      case 'reveal':
        return asked(invoke('reveal_app', { id: row.id, showing }));
      case 'copy-path':
        return asked(invoke('copy_text', { text: action.path, showing }));
      case 'new-app-command':
        return asked(invoke('new_app_command', { id: row.id, showing }));
    }
  }
  const ghost = $derived(current && !composing ? hint(current.keywords, current.params, query) : '');
  /** The command whose keyword is typed, when it has help. */
  const helpFor = $derived(current?.help && afterKeyword(current.keywords, query) !== null ? current.id : null);
  /**
   * Counts the times the files were read again (after a showing began, or after they changed on disk). The app
   * forgets `help_run` output then, so help asked for before is asked for again.
   */
  let filesRead = $state(0);
  let help = $state<{ id: string; epoch: number; token: number; help: Help | null; loading: boolean } | null>(null);
  /** Numbers each request for help, so an answer to an earlier one (from a previous showing) is not shown. */
  let helpTokens = 0;
  /**
   * Help asked for while the launcher is shown, by command id, so typing a keyword again (even while its `help_run`
   * still runs) does not run it again. Emptied when the window hides and when the files are read again.
   */
  const helpAsked = new Map<string, Promise<Help | null>>();

  $effect(() => {
    const id = helpFor;
    const epoch = filesRead;
    if (id === null) {
      help = null;
      return;
    }
    // Read without tracking: this effect sets `help` itself.
    const shown = untrack(() => help);
    if (shown?.id === id && shown.epoch === epoch) {
      return;
    }
    const request = { id, epoch, token: ++helpTokens, help: null, loading: true };
    help = request;
    // Only the answer to the latest request is shown.
    const answer = (found: Help | null) => {
      if (help?.token === request.token) help = { ...request, help: found, loading: false };
    };
    let asked = helpAsked.get(id);
    if (!asked) {
      asked = invoke<Help | null>('help', { id }).catch((error) => ({ text: null, output: null, error: String(error) }));
      helpAsked.set(id, asked);
    }
    asked.then(answer);
  });
  const icons = iconLoader(
    (icon) => invoke<ArrayBuffer>('icon', { icon }),
    (key, state) => (iconStates[key] = state),
  );

  $effect(() => {
    icons.load(rows.flatMap((row) => row.icons));
  });

  /** An image that arrived but cannot be drawn (a truncated PNG, a broken SVG): fall back to the next icon. */
  function markUndecodable(url: string) {
    for (const [key, state] of Object.entries(iconStates)) {
      if (state === url) iconStates[key] = 'failed';
    }
  }

  // Number of the current showing (0 while hidden). Sent with run requests so the app can match it against
  // the current showing. Prevents actions from a previous showing from running after the window reopens.
  let showing = 0;

  // The list and the showing number come from the same response. Stale responses are dropped whole,
  // so the number never goes stale on its own.
  const results = latestOnly<{ rows: Row[]; showing?: number; again?: boolean }>((found) => {
    // The list for the same text was read again (something arrived, the files changed): the user's choice stays.
    const chosen = found.again && moved ? rows[selected]?.id : undefined;
    rows = found.rows;
    selected = Math.max(
      0,
      rows.findIndex((row) => row.id === chosen),
    );
    if (found.showing !== undefined) {
      showing = found.showing;
    }
  });

  // Where keyboard input goes, written to the app's focus log when it is turned on. Never key values.
  let tracing = false;
  function trace(message: string) {
    if (tracing) invoke('focus_log', { message }).catch(() => {});
  }
  const focusTarget = () => {
    const element = document.activeElement;
    return element === input ? 'input' : (element?.tagName.toLowerCase() ?? 'none');
  };

  let timesHidden = 0;

  async function openSession() {
    // Focus before anything is fetched: a key pressed before the input has focus is lost, and the list may take
    // a moment (the files are read after the window appears).
    input?.focus();
    // This can be called for a notice while the window is open. Fetch the list for the text already typed.
    const hidden = timesHidden;
    const view = invoke<View>('open_session', { query });
    results.start(view.then((opened) => ({ rows: opened.rows, showing: opened.showing, again: true })));
    const opened = await view;
    // Added to those of this showing: a failure must not go because something else has news.
    notices = [...notices, ...opened.notices];
    // Not after the window was hidden (the app keeps them for the next showing), and not an older, shorter answer.
    if (hidden === timesHidden && opened.outputs.length > outputs.length) {
      outputs = [...opened.outputs].reverse();
      outputFirst = query === '' && !used;
      invoke('outputs_shown', { last: outputs[0].id }).catch(() => {});
    }
    configProblems = opened.problems;
    configDir = opened.config_dir;
    opacity = opened.opacity;
    applyTranslateSettings(opened.translate);
    chatSettings = opened.chat;
    sendTo = opened.send_to;
    if (opened.translated) {
      const { text, result, error } = opened.translated;
      query = text;
      translations += 1;
      translation = { text, loading: false, result, error };
      search(text);
    }
  }

  /** The settings were read: a translation shown under other settings (or with translation turned off) goes. */
  function applyTranslateSettings(settings: TranslateSettings | null) {
    if (JSON.stringify(settings) !== JSON.stringify(translateSettings)) {
      translation = null;
      translations += 1;
    }
    translateSettings = settings;
  }

  async function startTranslation() {
    const text = query;
    if (text.trim() === '') return;
    const token = ++translations;
    translation = { text, loading: true, result: null, error: null };
    try {
      const result = await invoke<Translation>('translate', { text });
      if (token === translations) translation = { text, loading: false, result, error: null };
    } catch (error) {
      if (token === translations) translation = { text, loading: false, result: null, error: String(error) };
    }
  }

  async function speakTranslation() {
    const result = shownTranslation?.result;
    if (!result || speaking) return;
    speaking = true;
    try {
      await invoke('speak', { text: result.translation, language: result.target_language });
    } catch (error) {
      if (translation) translation = { ...translation, error: String(error) };
    } finally {
      speaking = false;
    }
    input?.focus();
  }

  /** Opens the chat window with the typed text as the first message (a new conversation each time). */
  function startChat() {
    const text = query;
    if (text.trim() === '') return;
    invoke('quick_chat', { text }).catch((error) => {
      notices = [String(error)];
    });
  }

  /** The commands and apps were loaded again: search for the text typed so far in the new list. */
  async function refresh() {
    const refreshed = invoke<Refreshed>('refresh', { query });
    results.start(refreshed.then((found) => ({ rows: found.rows, again: true })));
    const found = await refreshed;
    configProblems = found.problems;
    applyTranslateSettings(found.translate);
    chatSettings = found.chat;
    sendTo = found.send_to;
  }

  function search(text: string) {
    results.start(invoke<Row[]>('search', { query: text }).then((found) => ({ rows: found })));
  }

  async function run(row: Row | undefined) {
    if (!row) {
      return;
    }
    // The app copies the answer to the text typed now. A click can come before the list caught up with the typing:
    // copy only if the answer shown is still the answer.
    if (row.id === CALC_ID) {
      const shown = row.title;
      const pickedIn = showing;
      await results.settled();
      if (pickedIn !== showing || rows.find((found) => found.id === CALC_ID)?.title !== shown) {
        return;
      }
    }
    // A required value is missing: put the keyword in the input, ready for it, instead of running.
    const completed = completion(row.keywords, row.params, query);
    if (completed !== null) {
      if (completed !== query) {
        query = completed;
        search(completed);
      } else {
        blocked = true;
      }
      input?.focus();
      return;
    }
    try {
      await invoke('run', { id: row.id, showing, query });
    } catch (error) {
      notices = [String(error)];
      configProblems = [];
    }
  }

  // If Enter is pressed before results for the typed text arrive, do not run a row from the old list.
  async function runSelected() {
    const pressedIn = showing;
    await results.settled();
    if (pressedIn === showing) {
      run(rows[selected]);
    }
  }

  /**
   * The Enter and Esc that closed the menu. Their repeats, until they are released, belong to the menu: held down, they
   * would otherwise run the launcher's selected row or hide the window. Kept while the window is hidden (the key may
   * still be held when it is shown again); a new press of the key, not a repeat, forgets it.
   */
  const menuClosedBy = new Set<string>();

  let keydowns = 0;
  function onKeydown(event: KeyboardEvent) {
    keydowns += 1;
    trace(`keydown target=${focusTarget()} composing=${event.isComposing} has_focus=${document.hasFocus()}`);
    // Clicking an error message or similar takes focus from the input. Return it on the next key.
    // Not for modifier shortcuts such as copy (returning focus would clear the selection).
    if (document.activeElement !== input && !event.metaKey && !event.ctrlKey) {
      input?.focus();
    }
    followModifiers(event);
    if (menuClosedBy.has(event.key)) {
      if (event.repeat) {
        event.preventDefault();
        return;
      }
      menuClosedBy.delete(event.key);
    }
    if (isMenuShortcut(event, mac)) {
      event.preventDefault();
      if (event.repeat) return;
      if (menu || menuComing) {
        menu = null;
        menuComing = null;
      } else {
        openSelectedMenu();
      }
      return;
    }
    if (menuComing) {
      const intent = intentFor(event);
      // As if the menu were there already: Esc closes only it, and holding Enter runs nothing later either.
      if (event.key === 'Enter' || event.key === 'Escape') menuClosedBy.add(event.key);
      if (intent !== null && intent !== 'settings') {
        // Meant for the menu, which is not there yet: the row it would act on is not known either.
        event.preventDefault();
        if (intent !== 'hide') return;
      }
      if (intent === 'hide' || intent === 'settings' || event.key.length === 1 || event.key === 'Backspace') menuComing = null;
      if (intent === 'hide') return;
    }
    const menuWasOpen = menu !== null;
    if (menu) {
      const action = menuKey(event, menu.active, menu.items.length);
      if (action.kind === 'ignore') {
        return;
      }
      if (action.kind !== 'move' && (event.key === 'Enter' || event.key === 'Escape')) {
        menuClosedBy.add(event.key);
      }
      if (action.kind === 'pass') {
        // Closed first, so typing goes on in the input and a quick feature's keys still work.
        menu = null;
      } else {
        event.preventDefault();
        if (action.kind === 'move') {
          menu.active = action.active;
        } else if (action.kind === 'close') {
          menu = null;
        } else if (!event.repeat) {
          pick(menu.items[action.index]);
        }
        return;
      }
    }
    const chatFit = chatSettings ? enterFit(event, chatSettings.modifier, modifierSides) : 'no';
    const translateFit = translateSettings ? enterFit(event, translateSettings.modifier, modifierSides) : 'no';
    if (chatFit === 'yes') {
      event.preventDefault();
      // Holding the keys repeats them: one chat, and the repeats must not run the selected row either.
      if (!event.repeat) startChat();
      return;
    }
    if (translateFit === 'yes') {
      event.preventDefault();
      // Holding the keys repeats them: one translation, and the repeats must not run the selected row either.
      if (!event.repeat) startTranslation();
      return;
    }
    const sendFits = sendTo.map((destination) =>
      destination.modifier ? enterFit(event, destination.modifier, modifierSides) : 'no',
    );
    const sending = sendTo[sendFits.indexOf('yes')];
    if (sending) {
      event.preventDefault();
      // Holding the keys repeats them: sent once, and the repeats must not run the selected row either.
      if (!event.repeat && query.trim() !== '') send(sending);
      return;
    }
    if (chatFit === 'side' || translateFit === 'side' || sendFits.includes('side')) {
      // The keys of a quick feature, but on the other side, or a side this window did not see go down (held since
      // before it was shown). Running the selected row instead would surprise; do nothing.
      event.preventDefault();
      return;
    }
    const intent = intentFor(event);
    if (!intent) {
      return;
    }
    event.preventDefault();
    // Enter with modifier keys that are no quick feature's: the menu's row was meant, not the selected one.
    if (intent === 'run' && menuWasOpen) {
      return;
    }
    if (intent === 'run' && shownTranslation?.result) {
      // A translation is shown for the text typed: Enter copies it.
      invoke('copy_text', { text: shownTranslation.result.translation, showing });
    } else if (intent === 'run' && copiesOutput) {
      copyOutput(outputs[0]);
    } else if (intent === 'run') {
      runSelected();
    } else if (intent === 'hide') {
      invoke('hide');
    } else if (intent === 'settings') {
      invoke('open_settings');
    } else {
      if (rows.length > 0) choose(moveSelection(selected, rows.length, intent === 'next' ? 1 : -1));
    }
  }

  /** Sends what is typed to a destination. An error (nothing could be started) is shown with the window kept open. */
  async function send(destination: Destination) {
    try {
      await invoke('run', { id: destination.id, showing, query });
    } catch (error) {
      notices = [String(error)];
      configProblems = [];
    }
  }

  function onKeyup(event: KeyboardEvent) {
    followModifiers(event);
    menuClosedBy.delete(event.key);
  }

  function onBackdropMousedown(event: MouseEvent) {
    if (event.target === event.currentTarget) {
      invoke('hide');
    }
  }

  $effect(() => {
    list?.children[selected]?.scrollIntoView({ block: 'nearest' });
  });

  onMount(() => {
    const unlisten = [
      listen<number>('launcher-shown', (event) => {
        trace(`shown event target=${focusTarget()} has_focus=${document.hasFocus()}`);
        showing = event.payload;
        // Icons that failed while hidden (offline, for instance) get another chance; the row keeps its type icon
        // until they load.
        for (const key of icons.retryFailed()) delete iconStates[key];
        openSession();
      }),
      // The list read after this showing began, or after the files changed on disk, is ready. A hidden window
      // loads it when shown.
      listen('launcher-refreshed', () => {
        helpAsked.clear();
        filesRead += 1;
        if (showing !== 0) refresh();
      }),
      listen('config-changed', () => {
        // An icon file may have been replaced or an icon value fixed.
        icons.reset();
        Object.values(iconStates).forEach((state) => state !== 'failed' && URL.revokeObjectURL(state));
        iconStates = {};
        helpAsked.clear();
        filesRead += 1;
        if (showing !== 0) refresh();
      }),
      // Clear on hide so the previous input does not flash when the window next appears.
      listen('launcher-hidden', () => {
        trace(`hidden after ${keydowns} keydowns`);
        menu = null;
        menuComing = null;
        keydowns = 0;
        showing = 0;
        query = '';
        blocked = false;
        outputs = [];
        outputFirst = false;
        used = false;
        moved = false;
        pointer = null;
        notices = [];
        timesHidden += 1;
        releaseModifiers();
        translation = null;
        translations += 1;
        help = null;
        helpAsked.clear();
        selected = 0;
        search('');
        // The window takes the keyboard before `launcher-shown` arrives. Keys typed in between must already find
        // the input: an input method that starts converting with no text field focused can get stuck until the
        // window is shown again.
        input?.focus();
      }),
    ];
    invoke<boolean>('focus_log_enabled').then((enabled) => {
      tracing = enabled;
      if (!enabled) return;
      for (const name of ['focus', 'blur']) {
        window.addEventListener(name, () => trace(`window ${name} target=${focusTarget()}`));
        input?.addEventListener(name, () => trace(`input ${name}`));
      }
      input?.addEventListener('compositionstart', () => trace('compositionstart'));
      input?.addEventListener('compositionend', () => trace('compositionend'));
      input?.addEventListener('input', () => trace('input event'));
    });
    openSession();
    return () => unlisten.forEach((pending) => pending.then((stop) => stop()));
  });
</script>

<svelte:window
  onkeydown={onKeydown}
  onkeyup={onKeyup}
  onblur={() => {
    releaseModifiers();
    menu = null;
    menuComing = null;
  }}
/>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="flex h-screen w-screen flex-col p-5 select-none" onmousedown={onBackdropMousedown}>
  <div
    class="flex max-h-full flex-col overflow-hidden rounded-2xl border border-zinc-600/60 text-zinc-100 shadow-xl"
    style:background-color="rgb(24 24 27 / {opacity}%)"
  >
    <div class="relative shrink-0">
      <input
        bind:this={input}
        bind:value={query}
        oninput={(event) => {
          blocked = false;
          outputFirst = false;
          used = true;
          moved = false;
          // Text can come without a key (dictation, a paste from the menu bar): the items were for the text before.
          menu = null;
          menuComing = null;
          search(event.currentTarget.value);
        }}
        oncompositionstart={() => (composing = true)}
        oncompositionend={() => (composing = false)}
        data-annotate="input-query"
        class="w-full bg-transparent px-5 py-4 text-xl outline-none placeholder:text-zinc-500"
        placeholder="Search commands and apps"
        autocomplete="off"
        autocorrect="off"
        autocapitalize="off"
        spellcheck="false"
        writingsuggestions="false"
      />
      {#if ghost}
        <!-- The typed text, invisible, pushes the hint to just after it. -->
        <div
          aria-hidden="true"
          data-annotate="input-hint"
          class="pointer-events-none absolute inset-0 overflow-hidden px-5 py-4 text-xl whitespace-pre"
        >
          <span class="invisible">{query}</span><span class="text-zinc-500">{ghost}</span>
        </div>
      {/if}
    </div>

    {#if translateSettings && (shownTranslation || (modifierHeld && query.trim() !== ''))}
      {@const key = `${modifierLabel(translateSettings.modifier, mac)}↵`}
      <div
        data-annotate="translation"
        class="max-h-64 shrink-0 overflow-y-auto border-t border-zinc-700 px-5 py-3 text-sm text-zinc-200 select-text"
      >
        {#if shownTranslation?.result}
          {@const result = shownTranslation.result}
          <!-- A script that prints only the translation names no languages. -->
          {#if result.source_language || result.target_language}
            <p class="text-xs text-zinc-500" data-annotate="translation-languages">
              {result.source_language} → {result.target_language}
            </p>
          {/if}
          <p class="mt-1 text-lg whitespace-pre-wrap text-zinc-100">{result.translation}</p>
          {#if result.pronunciation}
            <p class="mt-1 font-mono text-zinc-400">/{result.pronunciation}/</p>
          {/if}
          <div class="mt-2 flex items-center gap-3 text-xs text-zinc-500 select-none">
            <span>↵ Copy</span>
            {#if translateSettings.speak}
              <button
                type="button"
                class="rounded bg-zinc-700 px-2 py-0.5 text-zinc-200 hover:bg-zinc-600 disabled:opacity-50"
                disabled={speaking}
                onclick={speakTranslation}
              >
                {speaking ? 'Speaking…' : 'Speak'}
              </button>
            {/if}
            <span>{key} Translate again</span>
          </div>
        {:else if shownTranslation?.loading}
          <p class="text-zinc-500">Translating…</p>
        {/if}
        {#if shownTranslation?.error}
          <p class="text-amber-300">{shownTranslation.error}</p>
        {/if}
        {#if !shownTranslation?.result && !shownTranslation?.loading}
          <p class="text-xs text-zinc-400 select-none">
            {key} Quick translate ({direction(query, translateSettings.languages)})
          </p>
        {/if}
      </div>
    {/if}

    {#if outputs.length > 0}
      <div
        data-annotate="outputs"
        class="max-h-64 shrink-0 overflow-y-auto border-t border-zinc-700 px-5 py-3 text-sm text-zinc-200 select-text"
      >
        {#each outputs as output, index}
          <div data-annotate="output-{index}" class={index > 0 ? 'mt-3 border-t border-zinc-700/60 pt-3' : ''}>
            <div class="flex items-center gap-3 text-xs text-zinc-500 select-none">
              <span class="truncate">{output.title}</span>
              {#if output.text !== ''}
                <button
                  type="button"
                  data-annotate="output-copy-{index}"
                  class="shrink-0 rounded bg-zinc-700 px-2 py-0.5 text-zinc-200 hover:bg-zinc-600"
                  onclick={() => copyOutput(output)}
                >
                  {index === 0 && copiesOutput ? '↵ Copy' : 'Copy'}
                </button>
              {/if}
            </div>
            {#if output.text === ''}
              <p class="mt-1 text-zinc-400">Done. It printed nothing.</p>
            {:else}
              <pre class="mt-1 font-mono text-xs whitespace-pre-wrap break-words">{output.text}</pre>
            {/if}
          </div>
        {/each}
      </div>
    {/if}

    {#if chatSettings && chatModifierHeld && query.trim() !== ''}
      <div
        data-annotate="chat-hint"
        class="shrink-0 border-t border-zinc-700 px-5 py-3 text-xs text-zinc-400 select-none"
      >
        {chatHint(chatSettings, mac)}
      </div>
    {/if}

    {#if sendHeld && query.trim() !== ''}
      <div
        data-annotate="send-hint"
        class="shrink-0 border-t border-zinc-700 px-5 py-3 text-xs text-zinc-400 select-none"
      >
        {sendHeld.modifier && modifierLabel(sendHeld.modifier, mac)}↵ {sendHeld.title}
      </div>
    {/if}

    {#if (help && current?.id === help.id) || (blocked && current)}
      <div
        data-annotate="help"
        class="max-h-48 shrink-0 overflow-y-auto border-t border-zinc-700 px-5 py-2 text-xs text-zinc-300 select-text"
      >
        {#if blocked && current}
          <p class="text-amber-300">
            Type {missing(current.keywords, current.params, query)
              .map((param) => `<${param.name}>`)
              .join(' ')} after the keyword, then press Enter.
          </p>
        {/if}
        {#if help?.help?.text}
          <p class="whitespace-pre-wrap">{help.help.text}</p>
        {/if}
        {#if help?.help?.output}
          <pre class="mt-1 font-mono whitespace-pre-wrap text-zinc-400">{help.help.output}</pre>
        {/if}
        {#if help?.loading}
          <p class="text-zinc-500">Getting help…</p>
        {/if}
        {#if help?.help?.error}
          <p class="text-amber-300">{help.help.error}</p>
        {/if}
      </div>
    {/if}

    {#if rows.length > 0}
      <ul bind:this={list} role="listbox" class="min-h-0 overflow-y-auto border-t border-zinc-700 py-1">
        {#each rows as row, index (row.id)}
          {@const picture = pickIcon(row.icons, iconStates)}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <li
            data-annotate="row-{row.id}"
            role="option"
            aria-selected={index === selected}
            class="mx-1 flex cursor-default items-center gap-3 rounded-lg px-4 py-2 {index === selected
              ? 'bg-amber-500/25'
              : ''}"
            onmousemove={(event) => point(event, index)}
            onclick={() => run(row)}
            oncontextmenu={(event) => onContextMenu(event, row, index)}
          >
            <div class="flex size-8 shrink-0 items-center justify-center">
              {#if picture}
                <img
                  src={picture}
                  alt=""
                  class="size-8 object-contain"
                  draggable="false"
                  onerror={() => markUndecodable(picture)}
                />
              {:else}
                <TypeIcon kind={row.kind} />
              {/if}
            </div>
            <div class="flex min-w-0 flex-1 flex-col">
              <div class="flex items-center gap-2">
                <span class="truncate">{row.title}</span>
                {#each row.keywords as keyword (keyword)}
                  <span
                    class="shrink-0 rounded bg-zinc-700 px-1.5 text-xs text-zinc-300"
                  >
                    {keyword}
                  </span>
                {/each}
              </div>
              <span class="truncate text-xs text-zinc-400">{row.detail}</span>
            </div>
            <div class="flex shrink-0 flex-col items-end gap-0.5">
              <span class="text-xs text-zinc-500">{row.kind}</span>
              {#if row.hotkey}
                <span class="font-mono text-xs text-zinc-500">{row.hotkey}</span>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    {:else}
      <div class="border-t border-zinc-700 px-5 py-4 text-sm text-zinc-400">
        {#if query.trim() === ''}
          <p>No commands yet. Add one YAML file per command to:</p>
          <p class="select-text">{configDir}/commands</p>
        {:else}
          <p>Nothing matches.</p>
        {/if}
      </div>
    {/if}

    {#if problems.length > 0}
      <ul
        data-annotate="problems"
        class="max-h-24 shrink-0 overflow-y-auto border-t border-red-900 bg-red-950/60 px-5 py-2 text-xs text-red-300 select-text"
      >
        {#each problems as problem}
          <!-- A script's error can have several lines. -->
          <li class="whitespace-pre-wrap">{problem}</li>
        {/each}
      </ul>
    {/if}
  </div>
  {#if menu && menuPlace}
    <!-- A click outside the menu only closes it: it must not run the row under it or hide the window. -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="fixed inset-0 z-10"
      onmousedown={(event) => {
        event.stopPropagation();
        menu = null;
      }}
      oncontextmenu={(event) => event.preventDefault()}
    ></div>
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      bind:this={menuElement}
      role="menu"
      tabindex="-1"
      data-annotate="row-menu"
      class="fixed z-20 max-h-[calc(100vh-0.5rem)] max-w-[calc(100vw-0.5rem)] min-w-44 overflow-y-auto rounded-lg border border-zinc-600/60 bg-zinc-800 py-1 text-sm text-zinc-100 shadow-xl"
      style:left="{menuPlace.left}px"
      style:top="{menuPlace.top}px"
      style:visibility={menuWidth > 0 ? 'visible' : 'hidden'}
      bind:clientWidth={menuWidth}
      bind:clientHeight={menuHeight}
      onmousedown={(event) => event.stopPropagation()}
      oncontextmenu={(event) => event.preventDefault()}
    >
      {#each menu.items as item, index}
        {#if index === menu.sendFrom}
          <div role="separator" class="my-1 border-t border-zinc-600/60"></div>
        {/if}
        <button
          type="button"
          role="menuitem"
          data-annotate="row-menu-{index}"
          class="mx-1 flex w-[calc(100%-0.5rem)] items-center justify-between gap-6 rounded px-3 py-1 text-left {index ===
          menu.active
            ? 'bg-amber-500/25'
            : ''}"
          onmousemove={() => menu && (menu.active = index)}
          onclick={() => pick(item)}
        >
          <span class="truncate">{item.label}</span>
          {#if item.action.kind === 'run'}
            <span class="text-xs text-zinc-500">↵</span>
          {:else if item.action.kind === 'send' && item.action.to.modifier}
            <span class="text-xs text-zinc-500">{modifierLabel(item.action.to.modifier, mac)}↵</span>
          {/if}
        </button>
      {/each}
    </div>
  {/if}
</div>
