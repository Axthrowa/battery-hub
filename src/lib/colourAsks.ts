// Copyright (c) 2026 AxthrowA. All rights reserved.
const RETRY_MS = 5 * 60_000;
const TRIES = 4;

/** When to ask for the colours of a card's model: once, and a few times more while pictures fail to arrive. */
export class ColourAsks {
  private asked = new Map<string, { tries: number; next: number }>();

  /** True marks it as asked. */
  due(key: string, now: number): boolean {
    const { tries, next } = this.asked.get(key) ?? { tries: 0, next: 0 };
    if (now < next) return false;
    this.asked.set(key, { tries: tries + 1, next: Infinity });
    return true;
  }

  failed(key: string, now: number) {
    const asked = this.asked.get(key);
    if (asked && asked.tries < TRIES) asked.next = now + RETRY_MS;
  }
}
