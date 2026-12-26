// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

// The picture wired into `video`, letterboxed on black, or at its own size, with the safe areas over it when asked for,
// and what the frames say of it: their size, their rate, the timecode of the last one and how many were dropped before
// they reached the preview.

import { drawThePortViewerPixels, wordsOfTheMessageRead, type TatoAppViewConnection } from "@tatolab/tato-app-view-sdk";
import { createElement, useEffect, useRef, useState } from "react";

/** How the picture sits in the area. */
export type PictureFit = "fit" | "actual_size";

/** What the frames wired into `video` say of the picture, or why there is none. */
export type PictureReading = { kind: "waiting" } | { kind: "shown"; width: number; height: number; frames_per_second: number | null; frames_dropped_in_the_last_second: number; timecode: string } | { kind: "not_shown"; because: string };

/** How often the readout under the picture follows the frames, which arrive far faster. */
const READOUT_EVERY_MS = 250;
/** How much each new frame interval counts toward the frame rate shown, the rest kept from the frames before. */
const FRAME_RATE_SMOOTHING = 0.1;
/** The span of the project's time the dropped frames shown are counted over. */
const DROPPED_FRAMES_COUNTED_OVER_MICROSECONDS = 1_000_000;

/** `timestampMicroseconds` as hours, minutes, seconds and frames at `framesPerSecond`, as 00:12:41:17. */
export function timecodeOf(timestampMicroseconds: number, framesPerSecond: number | null): string {
  const totalSeconds = Math.max(timestampMicroseconds, 0) / 1_000_000;
  const wholeSeconds = Math.floor(totalSeconds);
  const frames = framesPerSecond === null ? 0 : Math.floor((totalSeconds - wholeSeconds) * Math.round(framesPerSecond));
  const twoDigits = (value: number) => String(value).padStart(2, "0");
  return [Math.floor(wholeSeconds / 3600), Math.floor(wholeSeconds / 60) % 60, wholeSeconds % 60, frames].map(twoDigits).join(":");
}

/**
 * The stream's frame rate after a frame `intervalMicroseconds` after the one the preview read before it, with
 * `framesDroppedBetween` frames written between them that never reached the preview, smoothed over the frames before it;
 * `null` until it is known. The dropped frames count toward the rate, so it is the rate the stream makes, not the one
 * the preview keeps up with.
 */
export function frameRateAfter(framesPerSecond: number | null, intervalMicroseconds: number, framesDroppedBetween = 0): number | null {
  if (intervalMicroseconds <= 0) return framesPerSecond;
  const rateOfThisInterval = ((1 + Math.max(framesDroppedBetween, 0)) * 1_000_000) / intervalMicroseconds;
  return framesPerSecond === null ? rateOfThisInterval : framesPerSecond + (rateOfThisInterval - framesPerSecond) * FRAME_RATE_SMOOTHING;
}

/** The frames dropped before they reached the preview over the last second of the project's time, by the frames that did. */
export class FramesDroppedInTheLastSecond {
  #framesRead: { timestampMicroseconds: number; droppedBefore: number }[] = [];

  /** Note a frame at `timestampMicroseconds` with `droppedBefore` frames dropped since the one before; returns the count over the second up to it. */
  noteFrame(timestampMicroseconds: number, droppedBefore: number): number {
    const latest = this.#framesRead.at(-1);
    if (latest !== undefined && timestampMicroseconds < latest.timestampMicroseconds) this.#framesRead = [];
    this.#framesRead.push({ timestampMicroseconds, droppedBefore: Math.max(droppedBefore, 0) });
    const countedFrom = timestampMicroseconds - DROPPED_FRAMES_COUNTED_OVER_MICROSECONDS;
    this.#framesRead = this.#framesRead.filter((frame) => frame.timestampMicroseconds > countedFrom);
    return this.#framesRead.reduce((total, frame) => total + frame.droppedBefore, 0);
  }

  /** Forget every frame noted, as when the picture stops. */
  forget(): void {
    this.#framesRead = [];
  }
}

/** The room the picture keeps clear of the area's edges, in pixels. */
const PICTURE_MARGIN_PX = 10;

/** The frame's size: the picture's own at 100%, or else as large as the area holds at the picture's shape, letterboxed; hidden until a picture arrives. */
function frameStyleOf(fit: PictureFit, size: { width: number; height: number } | null): Record<string, string | number> {
  if (size === null) return { display: "none" };
  if (fit === "actual_size") return { width: size.width, height: size.height };
  const shape = size.width / size.height;
  return { width: `min(100cqw - ${2 * PICTURE_MARGIN_PX}px, (100cqh - ${2 * PICTURE_MARGIN_PX}px) * ${shape})`, aspectRatio: `${size.width} / ${size.height}` };
}

/** The picture wired into `video`, drawn as it arrives, and its reading told to `onReading` a few times a second. */
export function PreviewPicture({ connection, fit, showsSafeAreas, onReading }: { connection: TatoAppViewConnection; fit: PictureFit; showsSafeAreas: boolean; onReading: (reading: PictureReading) => void }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState<{ width: number; height: number } | null>(null);
  useEffect(() => {
    let framesPerSecond: number | null = null;
    let lastTimestamp: number | null = null;
    const framesDropped = new FramesDroppedInTheLastSecond();
    let framesDroppedInTheLastSecond = 0;
    let lastReadoutAt = 0;
    const pictureSized = (width: number, height: number) =>
      setSize((shown) => (shown !== null && shown.width === width && shown.height === height ? shown : { width, height }));
    const canvasSized = (width: number, height: number): CanvasRenderingContext2D | null => {
      const canvas = canvasRef.current;
      if (canvas === null) return null;
      if (canvas.width !== width || canvas.height !== height) {
        canvas.width = width;
        canvas.height = height;
      }
      pictureSized(width, height);
      return canvas.getContext("2d");
    };
    const noteTheFrame = (timestamp: number, droppedBefore: number) => {
      if (lastTimestamp !== null) {
        framesPerSecond = frameRateAfter(framesPerSecond, timestamp - lastTimestamp, droppedBefore);
        framesDroppedInTheLastSecond = framesDropped.noteFrame(timestamp, droppedBefore);
      }
      lastTimestamp = timestamp;
    };
    const tellTheReading = (width: number, height: number, timestamp: number) => {
      const now = performance.now();
      if (now - lastReadoutAt < READOUT_EVERY_MS) return;
      lastReadoutAt = now;
      onReading({ kind: "shown", width, height, frames_per_second: framesPerSecond, frames_dropped_in_the_last_second: framesDroppedInTheLastSecond, timecode: timecodeOf(timestamp, framesPerSecond) });
    };
    const notShown = (because: string) => {
      framesPerSecond = null;
      lastTimestamp = null;
      framesDropped.forget();
      framesDroppedInTheLastSecond = 0;
      setSize(null);
      onReading({ kind: "not_shown", because });
    };
    return connection.watchInput(
      "video",
      (inputEvent) => {
        switch (inputEvent.kind) {
          case "image_frame": {
            const { video_frame: videoFrame, skipped_since_last_read: droppedBefore } = inputEvent;
            const { displayWidth: width, displayHeight: height, timestamp } = videoFrame;
            noteTheFrame(timestamp, droppedBefore);
            canvasSized(width, height)?.drawImage(videoFrame, 0, 0, width, height);
            videoFrame.close();
            tellTheReading(width, height, timestamp);
            return;
          }
          case "image_pixels": {
            const canvas = canvasRef.current;
            if (canvas === null) return;
            const { width, height, format_wire_name: formatWireName, bytes_per_row: bytesPerRow, pixels, timestamp_microseconds: timestamp, skipped_since_last_read: droppedBefore } = inputEvent;
            if (!drawThePortViewerPixels(canvas, width, height, formatWireName, bytesPerRow, pixels)) return notShown(`The preview can't draw ${formatWireName} pixels.`);
            // An app whose view SDK has no `timestamp_microseconds` sends copied pictures without it.
            if (timestamp !== undefined) noteTheFrame(timestamp, droppedBefore);
            pictureSized(width, height);
            tellTheReading(width, height, timestamp ?? 0);
            return;
          }
          case "message":
            return notShown(`video carries ${wordsOfTheMessageRead(inputEvent.reading)}, not a picture.`);
          case "unwired":
          case "reopening":
          case "ended":
            return notShown(inputEvent.because);
        }
      },
      notShown,
    );
  }, [connection, onReading]);
  return createElement(
    "div",
    { className: "preview-picture", "data-preview-fit": fit },
    createElement(
      "div",
      { className: "preview-picture-frame", style: frameStyleOf(fit, size) },
      createElement("canvas", { ref: canvasRef, className: "preview-picture-canvas", "aria-label": "The picture wired into video" }),
      showsSafeAreas ? createElement("div", { className: "preview-safe-area preview-safe-area-action", "aria-hidden": true }) : null,
      showsSafeAreas ? createElement("div", { className: "preview-safe-area preview-safe-area-title", "aria-hidden": true }) : null,
    ),
  );
}
