import { DurableObject } from 'cloudflare:workers';

import {
  CLOSE_JOIN_TIMEOUT,
  JOIN_TIMEOUT_MS,
  MAX_CONNECTIONS_PER_IP,
  MAX_MEMBERS,
  isIpOverLimit,
  isJoinExpired,
  isMemberId,
  isRoomFull,
  parseMessage,
  readSkin,
  reasonOf,
} from './protocol.ts';
import type { SealedBlob } from './protocol.ts';

interface MemberInfo {
  summoner_id: number;
  summoner_name: string;
  skin?: SealedBlob | null;
}

interface SocketAttachment {
  summoner_id?: number;
  summoner_name?: string;
  skin?: SealedBlob | null;
  pending_since?: number;
  ip?: string;
  room?: string;
  opened_at?: number;
  bad?: number;
}

const BROADCAST_INTERVAL_MS = 500;
const BAD_MESSAGE_LOG_EVERY = 50;

function log(level: 'info' | 'warn' | 'error', event: string, fields: Record<string, unknown> = {}) {
  console[level](JSON.stringify({ event, ...fields }));
}

type RoomEnv = Record<string, never>;

export class PartyRoom extends DurableObject<RoomEnv> {
  private lastBroadcast = 0;
  private broadcastPending = false;
  private roomPrefix: string | undefined;

  constructor(ctx: DurableObjectState, env: RoomEnv) {
    super(ctx, env);
    this.ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('ping', 'pong'));
  }

  async fetch(request: Request): Promise<Response> {
    this.roomPrefix ??= (new URL(request.url).searchParams.get('key') ?? '').slice(0, 8);
    const room_prefix = this.roomPrefix;
    const open = this.ctx
      .getWebSockets()
      .filter((ws) => ws.readyState === WebSocket.READY_STATE_OPEN);
    if (isRoomFull(open.length)) {
      log('warn', 'join_refused_room_full', { room_prefix, open: open.length, max: MAX_MEMBERS });
      return new Response('Room is full', { status: 409 });
    }
    const clientIp = request.headers.get('CF-Connecting-IP')?.trim() ?? '';
    if (clientIp) {
      let sameIp = 0;
      for (const ws of open) {
        const att = ws.deserializeAttachment() as SocketAttachment | null;
        if (att?.ip === clientIp) sameIp += 1;
      }
      if (isIpOverLimit(sameIp)) {
        log('warn', 'join_refused_ip_limit', { room_prefix, sameIp, max: MAX_CONNECTIONS_PER_IP });
        return new Response('Too many connections from this IP', { status: 429 });
      }
    }

    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    this.ctx.acceptWebSocket(server);
    const now = Date.now();
    const pending: SocketAttachment = { pending_since: now, room: room_prefix, opened_at: now };
    if (clientIp) pending.ip = clientIp;
    server.serializeAttachment(pending);
    await this.scheduleAlarmAt(now + JOIN_TIMEOUT_MS);
    server.send(JSON.stringify({ type: 'members', members: this.getMembers() }));
    log('info', 'join_accepted', { room_prefix, open: open.length + 1 });
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer) {
    const parsed = parseMessage(message);
    if (!parsed.ok) {
      this.noteBad(ws, 'message_dropped', { reason: parsed.reason, ...parsed.fields });
      if (parsed.close) ws.close(parsed.close.code, parsed.close.text);
      return;
    }
    const msg = parsed.msg;

    switch (msg.type) {
      case 'join': {
        const id = msg.summoner_id;
        if (!isMemberId(id)) {
          this.noteBad(ws, 'join_dropped', { reason: 'invalid_member_id', id_type: typeof id });
          return;
        }
        const prev = ws.deserializeAttachment() as SocketAttachment | null;
        const info: SocketAttachment = { summoner_id: id, summoner_name: '' };
        if (prev?.ip) info.ip = prev.ip;
        if (prev?.room) info.room = prev.room;
        if (prev?.opened_at !== undefined) info.opened_at = prev.opened_at;
        if (prev?.bad !== undefined) info.bad = prev.bad;
        const replaced = this.dropStaleConnections(ws, id);
        ws.serializeAttachment(info);
        if (!prev?.summoner_id) {
          const join_ms = prev?.pending_since === undefined ? undefined : Date.now() - prev.pending_since;
          log('info', 'member_joined', { room_prefix: this.prefix(), members_after: this.getMembers().length, replaced, join_ms });
        }
        await this.scheduleBroadcast();
        break;
      }
      case 'skin': {
        const existing = ws.deserializeAttachment() as SocketAttachment | null;
        if (!existing?.summoner_id) {
          this.noteBad(ws, 'skin_dropped', { reason: 'skin_before_join' });
          return;
        }
        const skin = readSkin(msg.skin);
        if (skin === undefined) {
          this.noteBad(ws, 'skin_dropped', { reason: 'invalid_blob', ...blobShape(msg.skin) });
          return;
        }
        existing.skin = skin;
        ws.serializeAttachment(existing);
        await this.scheduleBroadcast();
        break;
      }
      case 'leave': {
        const leaving = ws.deserializeAttachment() as SocketAttachment | null;
        ws.close(1000, 'client left');
        if (leaving?.summoner_id) {
          log('info', 'member_left', { room_prefix: this.prefix(), members_after: this.getMembers().length, lifetime_ms: lifetimeOf(leaving) });
        }
        break;
      }
      default:
        this.noteBad(ws, 'message_dropped', { reason: 'unknown_type' });
    }
  }

  async webSocketClose(ws: WebSocket, code: number, reason: string, wasClean: boolean) {
    const closing = ws.deserializeAttachment() as SocketAttachment | null;
    this.forget(ws);
    log('info', 'socket_closed', {
      room_prefix: this.prefix(),
      code,
      wasClean,
      reason_len: reason.length,
      joined: Boolean(closing?.summoner_id),
      members_after: this.getMembers().length,
      lifetime_ms: lifetimeOf(closing),
    });
    this.broadcastMembers();
  }

  async webSocketError(ws: WebSocket, error: unknown) {
    log('warn', 'socket_error', { room_prefix: this.prefix(), error: reasonOf(error) });
    this.forget(ws);
    this.broadcastMembers();
  }

  private prefix(): string | undefined {
    if (this.roomPrefix === undefined) {
      for (const ws of this.ctx.getWebSockets()) {
        const att = ws.deserializeAttachment() as SocketAttachment | null;
        if (att?.room) {
          this.roomPrefix = att.room;
          break;
        }
      }
    }
    return this.roomPrefix;
  }

  private noteBad(ws: WebSocket, event: string, fields: Record<string, unknown>) {
    const att = ws.deserializeAttachment() as SocketAttachment | null;
    const count = (att?.bad ?? 0) + 1;
    if (att) {
      att.bad = count;
      ws.serializeAttachment(att);
    }
    if (count === 1 || count % BAD_MESSAGE_LOG_EVERY === 0) {
      log('warn', event, { room_prefix: this.prefix(), count, ...fields });
    }
  }

  private forget(ws: WebSocket) {
    try {
      ws.serializeAttachment(null);
    } catch (error) {
      log('warn', 'forget_failed', { error: reasonOf(error) });
    }
  }

  private dropStaleConnections(current: WebSocket, id: number): number {
    let replaced = 0;
    for (const ws of this.ctx.getWebSockets()) {
      if (ws === current) continue;
      const info = ws.deserializeAttachment() as MemberInfo | null;
      if (info?.summoner_id !== id) continue;
      this.forget(ws);
      replaced += 1;
      log('info', 'member_replaced', { room_prefix: this.prefix(), close_code: 4000 });
      try {
        ws.close(4000, 'replaced by a newer connection');
      } catch (error) {
        log('warn', 'replace_close_failed', { room_prefix: this.prefix(), error: reasonOf(error) });
      }
    }
    return replaced;
  }

  private getMembers(): MemberInfo[] {
    const members: MemberInfo[] = [];
    for (const ws of this.ctx.getWebSockets()) {
      if (ws.readyState !== WebSocket.READY_STATE_OPEN) continue;
      const info = ws.deserializeAttachment() as SocketAttachment | null;
      if (info?.summoner_id) {
        const member: MemberInfo = {
          summoner_id: info.summoner_id,
          summoner_name: info.summoner_name ?? '',
        };
        if (info.skin !== undefined) member.skin = info.skin;
        members.push(member);
      }
    }
    return members;
  }

  async alarm() {
    const nextPendingDeadline = this.expirePendingSockets();
    if (this.broadcastPending) {
      this.broadcastPending = false;
      this.broadcastMembers();
    }
    if (nextPendingDeadline !== null) {
      await this.scheduleAlarmAt(nextPendingDeadline);
    }
  }

  private expirePendingSockets(): number | null {
    const now = Date.now();
    let nextDeadline: number | null = null;
    for (const ws of this.ctx.getWebSockets()) {
      if (ws.readyState !== WebSocket.READY_STATE_OPEN) continue;
      const info = ws.deserializeAttachment() as SocketAttachment | null;
      if (!info || info.summoner_id || info.pending_since === undefined) continue;
      if (isJoinExpired(info.pending_since, now)) {
        this.forget(ws);
        log('info', 'join_timeout_closed', {
          room_prefix: this.prefix(),
          close_code: CLOSE_JOIN_TIMEOUT,
          pending_ms: now - info.pending_since,
        });
        try {
          ws.close(CLOSE_JOIN_TIMEOUT, 'join timeout');
        } catch (error) {
          log('warn', 'join_timeout_close_failed', { room_prefix: this.prefix(), error: reasonOf(error) });
        }
      } else {
        const due = info.pending_since + JOIN_TIMEOUT_MS;
        nextDeadline = nextDeadline === null ? due : Math.min(nextDeadline, due);
      }
    }
    return nextDeadline;
  }

  private async scheduleAlarmAt(due: number) {
    const existing = await this.ctx.storage.getAlarm();
    if (existing === null || due < existing) {
      await this.ctx.storage.setAlarm(due);
    }
  }

  private async scheduleBroadcast() {
    const due = this.lastBroadcast + BROADCAST_INTERVAL_MS;
    if (Date.now() >= due) {
      this.broadcastPending = false;
      this.broadcastMembers();
      return;
    }
    this.broadcastPending = true;
    await this.scheduleAlarmAt(due);
  }

  private broadcastMembers() {
    this.lastBroadcast = Date.now();
    const payload = JSON.stringify({ type: 'members', members: this.getMembers() });
    let failed = 0;
    let members = 0;
    let firstError: string | undefined;
    for (const ws of this.ctx.getWebSockets()) {
      if (ws.readyState !== WebSocket.READY_STATE_OPEN) continue;
      members += 1;
      try {
        ws.send(payload);
      } catch (error) {
        failed += 1;
        firstError ??= reasonOf(error);
        this.forget(ws);
        try {
          ws.close(1011, 'send failed');
        } catch (closeError) {
          firstError ??= reasonOf(closeError);
        }
      }
    }
    if (failed > 0) log('warn', 'broadcast_send_failed', { room_prefix: this.prefix(), members, failed, firstError });
  }
}

function lifetimeOf(att: SocketAttachment | null): number | undefined {
  return att?.opened_at === undefined ? undefined : Date.now() - att.opened_at;
}

function blobShape(value: unknown): Record<string, unknown> {
  if (typeof value !== 'object' || value === null) return { skin_type: value === null ? 'null' : typeof value };
  const blob = value as Record<string, unknown>;
  return {
    v: typeof blob.v === 'number' ? blob.v : typeof blob.v,
    c_len: typeof blob.c === 'string' ? blob.c.length : typeof blob.c,
    n_len: typeof blob.n === 'string' ? blob.n.length : typeof blob.n,
  };
}
