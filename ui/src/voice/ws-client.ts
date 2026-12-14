import { wsUrl } from "../api";

export interface VoiceSocketHandlers {
  canConnect(): boolean;
  isActive(): boolean;
  onOpen(): void;
  onClose(): void;
  onBinary(data: ArrayBuffer | Blob, isCurrent: () => boolean): void;
  onJson(msg: any): void;
  onStatusChange(ok: boolean): void;
}

export class VoiceWsClient {
  private ws: WebSocket | null = null;
  private retry = 0;
  private reconnectTimer: number | undefined;
  private intentionalClose = false;

  socket(): WebSocket | null {
    return this.ws;
  }

  isOpen(): boolean {
    return !!this.ws && this.ws.readyState === 1;
  }

  sendJson(payload: unknown): boolean {
    if (this.ws && this.ws.readyState === 1) {
      this.ws.send(JSON.stringify(payload));
      return true;
    }
    return false;
  }

  sendBinary(buf: ArrayBuffer): boolean {
    if (this.ws && this.ws.readyState === 1) {
      this.ws.send(buf);
      return true;
    }
    return false;
  }

  close(onStatusChange?: (ok: boolean) => void): void {
    this.intentionalClose = true;
    clearTimeout(this.reconnectTimer);
    this.reconnectTimer = undefined;
    this.retry = 0;
    const cur = this.ws;
    this.ws = null;
    if (cur) {
      try {
        cur.close();
      } catch (err) {
        console.warn("[voice-ws] close socket:", err);
      }
    }
    onStatusChange?.(false);
  }

  connect(handlers: VoiceSocketHandlers): void {
    if (!handlers.canConnect()) return;
    clearTimeout(this.reconnectTimer);
    this.reconnectTimer = undefined;
    this.intentionalClose = false;
    const prev = this.ws;
    this.ws = null;
    if (prev) {
      try {
        prev.onclose = null;
        prev.onerror = null;
        prev.close();
      } catch (err) {
        console.warn("[voice-ws] replace previous socket:", err);
      }
    }
    const sock = new WebSocket(wsUrl("/ws/voice"));
    sock.binaryType = "arraybuffer";
    this.ws = sock;
    sock.onopen = () => {
      if (this.ws !== sock) return;
      this.retry = 0;
      handlers.onStatusChange(true);
      handlers.onOpen();
    };
    sock.onclose = () => {
      if (this.ws !== sock) return;
      this.ws = null;
      handlers.onStatusChange(false);
      handlers.onClose();
      if (!this.intentionalClose && handlers.isActive()) {
        this.retry = Math.min(this.retry + 1, 6);
        const delay = Math.min(30000, 800 * 2 ** (this.retry - 1));
        this.reconnectTimer = window.setTimeout(() => {
          if (!this.intentionalClose && handlers.isActive()) this.connect(handlers);
        }, delay);
      }
    };
    sock.onerror = () => {
      if (this.ws !== sock) return;
      handlers.onStatusChange(false);
      try {
        sock.close();
      } catch (err) {
        console.warn("[voice-ws] close errored socket:", err);
      }
    };
    sock.onmessage = (ev) => {
      if (this.ws !== sock) return;
      if (ev.data instanceof ArrayBuffer || ev.data instanceof Blob) {
        handlers.onBinary(ev.data, () => this.ws === sock);
        return;
      }
      let msg: any;
      try {
        msg = JSON.parse(ev.data);
      } catch (err) {
        console.warn("[voice-ws] malformed JSON frame:", err);
        return;
      }
      handlers.onJson(msg);
    };
  }
}
