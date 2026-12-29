// A minimal client of the Chrome DevTools Protocol, for `just verify`.

/** The Chrome DevTools Protocol over a WebSocket: commands and their answers. */
export class Cdp {
  #next = 1;
  readonly #waiting = new Map<
    number,
    {
      resolve: (value: Record<string, unknown>) => void;
      reject: (e: Error) => void;
    }
  >();

  private constructor(private readonly socket: WebSocket) {
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      const waiting = this.#waiting.get(message.id);
      if (waiting === undefined) return;
      this.#waiting.delete(message.id);
      if (message.error) {
        waiting.reject(new Error(JSON.stringify(message.error)));
      } else waiting.resolve(message.result);
    };
    socket.onclose = () => {
      for (const { reject } of this.#waiting.values()) {
        reject(new Error("the browser closed"));
      }
      this.#waiting.clear();
    };
  }

  static connect(url: string): Promise<Cdp> {
    const socket = new WebSocket(url);
    return new Promise((resolve, reject) => {
      socket.onopen = () => resolve(new Cdp(socket));
      socket.onerror = () =>
        reject(new Error(`cannot reach the browser at ${url}`));
    });
  }

  send(
    method: string,
    params: object = {},
    sessionId?: string,
  ): Promise<Record<string, unknown>> {
    const id = this.#next++;
    return new Promise((resolve, reject) => {
      this.#waiting.set(id, { resolve, reject });
      this.socket.send(JSON.stringify({ id, method, params, sessionId }));
    });
  }

  close(): void {
    this.socket.close();
  }
}
