<script lang="ts">
  import { collectAnswers, emptyDraft, setText, toggleOption } from '$ai-chat/questions.ts';
  import type { QuestionItem } from '$ai-chat/types.ts';

  let {
    item,
    onAnswer,
  }: {
    item: QuestionItem;
    /** Question → answer. null declines without answering. */
    onAnswer: (answers: Record<string, string> | null) => void;
  } = $props();

  // The answers being typed. The questions do not change, so the drafts are made from the first list.
  // svelte-ignore state_referenced_locally
  let drafts = $state(item.questions.map((question) => emptyDraft(question, item.input)));
  const answers = $derived(collectAnswers(item.questions, drafts));
</script>

<div class="flex flex-col gap-2 rounded-lg border border-amber-500/40 p-2" data-annotate="chat-question">
  {#if item.title}<strong>{item.title}</strong>{/if}
  {#if item.decision}
    {#if item.decision === 'declined'}
      <p class="text-zinc-500">Not answered</p>
    {:else}
      {#each Object.entries(item.answers) as [question, answer] (question)}
        <p><span class="text-zinc-500">{question}</span> {answer}</p>
      {/each}
    {/if}
  {:else}
    {#each item.questions as question, index (question.question)}
      <div class="flex flex-col gap-1">
        <p>{question.question}</p>
        {#if question.description}<p class="text-xs text-zinc-500">{question.description}</p>{/if}
        {#if question.options.length > 0}
          <div class="flex flex-wrap gap-1">
            {#each question.options as option (option.label)}
              <button
                type="button"
                data-annotate="button-chat-question-option"
                title={option.description}
                class="rounded border px-2 py-0.5 {drafts[index].selected.includes(option.label)
                  ? 'border-amber-500 bg-amber-500/30 text-zinc-100'
                  : 'border-zinc-600 bg-zinc-800 hover:bg-zinc-700'}"
                onclick={() => toggleOption(question, drafts[index], option.label)}
              >
                {option.label}
              </button>
            {/each}
          </div>
        {/if}
        <input
          data-annotate="input-chat-question"
          class="rounded border border-zinc-600 bg-zinc-800 px-2 py-0.5 outline-none focus:border-amber-500/60"
          type={question.kind === 'number' ? 'number' : 'text'}
          placeholder={question.placeholder || (question.kind === 'choice' ? 'Another answer' : '')}
          min={question.min}
          max={question.max}
          step={question.step}
          value={drafts[index].text}
          oninput={(event) => setText(question, drafts[index], event.currentTarget.value)}
        />
      </div>
    {/each}
    <div class="flex gap-2">
      <button
        type="button"
        data-annotate="button-chat-answer"
        class="rounded bg-amber-600 px-3 py-0.5 text-zinc-950 hover:bg-amber-500 disabled:opacity-50"
        disabled={!answers}
        onclick={() => answers && onAnswer(answers)}
      >
        Answer
      </button>
      <button
        type="button"
        data-annotate="button-chat-decline"
        class="rounded border border-zinc-600 bg-zinc-800 px-3 py-0.5 hover:bg-zinc-700"
        onclick={() => onAnswer(null)}
      >
        Decline
      </button>
    </div>
  {/if}
</div>
