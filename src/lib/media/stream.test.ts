// Copied from lexpad_front apps/web/src/features/player/stream.test.ts; keep them equal.
/**
 * FFmpeg can exit with an error after it wrote the film to its end; the last pull then answers 500.
 * Desktop 0.3.43 showed "Something went wrong while preparing this video" as a film simply ended
 * (owner, 2 Dec 2026). With everything buffered to the end it is the end of the stream; earlier it is
 * still an error.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Playback, Run } from './api.js';
import { StreamPlayer } from './stream.js';

function fakeVideo(bufferedEnd: number): HTMLVideoElement {
  const v = document.createElement('video');
  Object.defineProperty(v, 'currentTime', { value: 30, writable: true });
  Object.defineProperty(v, 'buffered', {
    value: { length: 1, start: () => 0, end: () => bufferedEnd },
  });
  return v;
}

async function lastPullFails(bufferedEnd: number) {
  const onError = vi.fn();
  const player = new StreamPlayer(fakeVideo(bufferedEnd), { onError });
  const run: Run = { url: 'lexmedia://s/1/1', start: 0 };
  const inner = player as unknown as {
    playback: Playback;
    run: Run;
    runToken: number;
    pull: (run: Run, token: number) => Promise<void>;
  };
  inner.playback = { duration: 60, timeOffset: 0 } as unknown as Playback;
  inner.run = run;
  inner.runToken = 1;
  vi.stubGlobal(
    'fetch',
    vi.fn(() => Promise.resolve(new Response('ffmpeg exit status: 1', { status: 500 }))),
  );
  // Nothing ahead of the playhead is wanted past 45 s, so the first pass asks at once.
  Object.defineProperty(player, 'ahead', { value: () => 0 });
  await inner.pull(run, 1);
  return onError;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('the last pull of a film', () => {
  it('failing with the film buffered to its end is the end, not an error', async () => {
    expect(await lastPullFails(59.5)).not.toHaveBeenCalled();
  });

  it('failing half way is still an error', async () => {
    expect(await lastPullFails(31)).toHaveBeenCalledWith('ffmpeg exit status: 1');
  });
});

/**
 * Sentry, 24 Dec 2026 (Android 2.4.2): the element had failed, the bytes on their way were appended all the
 * same, and the refusal (InvalidStateError) was an unhandled rejection.
 */
describe('a picture that takes no more bytes', () => {
  const refusal = 'The HTMLMediaElement.error attribute is not null.';

  async function appendRefused(options: { error?: MediaError; bufferedEnd?: number; replaced?: boolean }) {
    const onError = vi.fn();
    const video = fakeVideo(options.bufferedEnd ?? 31);
    Object.defineProperty(video, 'error', { value: options.error ?? null });
    const player = new StreamPlayer(video, { onError });
    const run: Run = { url: 'lexmedia://s/1/1', start: 0 };
    const inner = player as unknown as {
      playback: Playback;
      run: Run;
      runToken: number;
      sb: unknown;
      pull: (run: Run, token: number) => Promise<void>;
    };
    inner.playback = { duration: 60, timeOffset: 0 } as unknown as Playback;
    inner.run = run;
    inner.runToken = 1;
    inner.sb = {
      updating: false,
      appendBuffer: () => {
        if (options.replaced === true) inner.runToken = 2;
        throw new DOMException(refusal, 'InvalidStateError');
      },
    };
    const fetched = vi.fn(() => Promise.resolve(new Response(new Uint8Array([1, 2, 3]))));
    vi.stubGlobal('fetch', fetched);
    Object.defineProperty(player, 'ahead', { value: () => 0 });
    await inner.pull(run, 1);
    expect(fetched).toHaveBeenCalledTimes(1);
    return onError;
  }

  it('tells the Player, and pulls no more', async () => {
    const onError = await appendRefused({});
    expect(onError).toHaveBeenCalledTimes(1);
    expect(onError).toHaveBeenCalledWith(expect.stringContaining(refusal));
  });

  it('leaves it to the element when the element says the error itself', async () => {
    const error = { code: 3, message: 'decode' } as MediaError;
    expect(await appendRefused({ error })).not.toHaveBeenCalled();
  });

  it('is the end when the film is buffered to its end', async () => {
    expect(await appendRefused({ bufferedEnd: 59.5 })).not.toHaveBeenCalled();
  });

  it('says nothing about a stream already replaced', async () => {
    expect(await appendRefused({ replaced: true })).not.toHaveBeenCalled();
  });
});
