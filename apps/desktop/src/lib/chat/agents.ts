// Picks the protocol of each CLI from the shared chat engine (vendor/beckwell-ai-chat). fm's is made in
// chat.svelte.ts: it needs the calls that start and stop a process per message.
import { createClaudeProtocol } from '$ai-chat/claude.ts';
import { createCodexProtocol } from '$ai-chat/codex.ts';
import type { ChatHost, ChatProtocol, ProtocolOptions } from '$ai-chat/types.ts';

/** The AI a chat runs (`quick_chat.provider`). */
export type Provider = 'claude' | 'codex' | 'fm';
/** Those that run for the whole conversation and exchange JSON lines. */
export type AgentProvider = Exclude<Provider, 'fm'>;

const CLIENT_INFO = { name: 'flintkey', title: 'Flintkey', version: '0' };

export function mcpToolsRemainMessage(servers: string[]): string {
  return `Some MCP servers could not be turned off (${servers.join(', ')}). With \`quick_chat.inherit: true\` in settings.yaml, the chat starts with your own Codex settings, MCP servers included.`;
}

export function createProtocol(agent: AgentProvider, host: ChatHost, options: ProtocolOptions): ChatProtocol {
  return agent === 'codex'
    ? createCodexProtocol(host, { clientInfo: CLIENT_INFO, mcpToolsRemainMessage, ...options })
    : createClaudeProtocol(host, options);
}
