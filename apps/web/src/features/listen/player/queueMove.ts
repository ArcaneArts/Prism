import type { QueueMoveDto } from "@prism/api-client";
import type { AudioQueueItem, RepeatMode } from "@prism/player";
import { toQueueItemFromStart } from "../audio";
import { restoreAudio, type AudioSnapshot } from "../../../lib/audioStore";
import { useAudioStore } from "../../../lib/audioStore";

export interface QueueMoveStage {
  mediaFileId: string;
  positionMs: number;
  playbackRate: number;
  skipSilence: boolean;
  onReported?: (sessionId: string) => void;
  onFailed?: (message: string) => void;
}

const staged = new WeakMap<AudioQueueItem, QueueMoveStage>();

function repeatMode(repeat: QueueMoveDto["queue"]["repeat"]): RepeatMode {
  return repeat;
}

export function stageQueueMove(move: QueueMoveDto, stage: QueueMoveStage): AudioQueueItem {
  if (move.items.length === 0 || move.queue.current_index >= move.items.length) {
    throw new Error("The paused queue is no longer available");
  }
  const snapshot: AudioSnapshot = {
    queue: move.items.map(toQueueItemFromStart),
    currentIndex: move.queue.current_index,
    positionMs: move.position_ms,
    shuffle: move.queue.shuffle,
    repeat: repeatMode(move.queue.repeat),
    playbackRate: stage.playbackRate,
    playing: false,
  };
  restoreAudio(snapshot);
  const state = useAudioStore.getState();
  const item = state.queue[state.currentIndex];
  if (!item) throw new Error("The paused queue is no longer available");
  staged.set(item, stage);
  state.setPlaybackRate(stage.playbackRate);
  state.setSkipSilence(stage.skipSilence);
  return item;
}

export function queueMoveStage(item: AudioQueueItem): QueueMoveStage | null {
  return staged.get(item) ?? null;
}

export function reportQueueMoveAccepted(item: AudioQueueItem, sessionId: string) {
  staged.get(item)?.onReported?.(sessionId);
}

export function failQueueMove(item: AudioQueueItem, message: string) {
  const stage = staged.get(item);
  if (!stage) return;
  staged.delete(item);
  stage.onFailed?.(message);
}

export function clearQueueMove(item: AudioQueueItem) {
  staged.delete(item);
}
