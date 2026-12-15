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
}

const BROADCAST_INTERVAL_MS = 500;

function log(level: 'info' | 'warn' | 'error', event: string, fields: Record<string, unknown> = {}) {
  console[level](JSON.stringify({ event, ...fields }));
}

type RoomEnv = Record<string, never>;

export class PartyRoom extends DurableObject<RoomEnv> {
  private lastBroadcast = 0;
  private broadcastPending = false;

  constructor(ctx: DurableObjectState, env: RoomEnv) {
    super(ctx, env);
    this.ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('ping', 'pong'));
  }

  async fetch(request: Request): Promise<Response> {
    const open = this.ctx
      .getWebSockets()
      .filter((ws) => ws.readyState === WebSocket.READY_STATE_OPEN);
    if (isRoomFull(open.length)) {
      log('warn', 'join_refused_room_full', { open: open.length, max: MAX_MEMBERS });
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
        log('warn', 'join_refused_ip_limit', { sameIp, max: MAX_CONNECTIONS_PER_IP });
        return new Response('Too many connections from this IP', { status: 429 });
      }
    }

    const pair = new WebSocketPair();
    const [client, server] = Object.values(pair);
    this.ctx.acceptWebSocket(server);
    const now = Date.now();
    const pending: SocketAttachment = clientIp
      ? { pending_since: now, ip: clientIp }
      : { pending_since: now };
    server.serializeAttachment(pending);
    await this.scheduleAlarmAt(now + JOIN_TIMEOUT_MS);
    server.send(JSON.stringify({ type: 'members', members: this.getMembers() }));
    return new Response(null, { status: 101, webSocket: client });
  }

  async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer) {
    const parsed = parseMessage(message);
    if (!parsed.ok) {
      log('warn', 'message_dropped', { reason: parsed.reason, ...parsed.fields });
      if (parsed.close) ws.close(parsed.close.code, parsed.close.text);
      return;
    }
    const msg = parsed.msg;

    switch (msg.type) {
      case 'join': {
        const id = msg.summoner_id;
        if (!isMemberId(id)) {
          log('warn', 'join_dropped', { reason: 'invalid_member_id' });
          return;
        }
        const prev = ws.deserializeAttachment() as SocketAttachment | null;
        const info: SocketAttachment = prev?.ip
          ? { summoner_id: id, summoner_name: '', ip: prev.ip }
          : { summoner_id: id, summoner_name: '' };
        this.dropStaleConnections(ws, id);
        ws.serializeAttachment(info);
        await this.scheduleBroadcast();
        break;
      }
      case 'skin': {
        const existing = ws.deserializeAttachment() as SocketAttachment | null;
        if (!existing?.summoner_id) {
          log('warn', 'skin_dropped', { reason: 'skin_before_join' });
          return;
        }
        const skin = readSkin(msg.skin);
        if (skin === undefined) {
          log('warn', 'skin_dropped', { reason: 'invalid_blob' });
          return;
        }
        existing.skin = skin;
        ws.serializeAttachment(existing);
        await this.scheduleBroadcast();
        break;
      }
      case 'leave': {
        ws.close(1000, 'client left');
        break;
      }
      default:
        log('warn', 'message_dropped', { reason: 'unknown_type' });
    }
  }

  async webSocketClose(ws: WebSocket) {
    this.forget(ws);
    this.broadcastMembers();
  }

  async webSocketError(ws: WebSocket, error: unknown) {
    log('warn', 'socket_error', { error: reasonOf(error) });
    this.forget(ws);
    this.broadcastMembers();
  }

  private forget(ws: WebSocket) {
    try {
      ws.serializeAttachment(null);
    } catch (error) {
      log('warn', 'forget_failed', { error: reasonOf(error) });
    }
  }

  private dropStaleConnections(current: WebSocket, id: number) {
    for (const ws of this.ctx.getWebSockets()) {
      if (ws === current) continue;
      const info = ws.deserializeAttachment() as MemberInfo | null;
      if (info?.summoner_id !== id) continue;
      this.forget(ws);
      log('info', 'member_replaced');
      try {
        ws.close(4000, 'replaced by a newer connection');
      } catch (error) {
        log('warn', 'replace_close_failed', { error: reasonOf(error) });
      }
    }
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
        log('info', 'join_timeout_closed');
        try {
          ws.close(CLOSE_JOIN_TIMEOUT, 'join timeout');
        } catch (error) {
          log('warn', 'join_timeout_close_failed', { error: reasonOf(error) });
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
    let firstError: string | undefined;
    for (const ws of this.ctx.getWebSockets()) {
      if (ws.readyState !== WebSocket.READY_STATE_OPEN) continue;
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
    if (failed > 0) log('warn', 'broadcast_send_failed', { failed, firstError });
  }
}
