# Planning camera handoff

The real Solved Exile planner and the game have separate pan and zoom
states. The previous overlay projected site pixels into the game, but
switching to the full planner did not change its camera.

## Behavior

- Use the current verified game camera as the reference, not the last
  displayed planner pixels.
- On an explicit Planning switch, hold the game view briefly while the
  hidden planner camera aligns. Show progress, and block game-tree input
  during the held switch. Reveal the full interactive planner only after
  verification or a bounded fallback.
- On Actual allocation, reveal the game immediately. Align the hidden
  planner in the background. The comparison uses the current game frame
  throughout, without waiting for the site image.
- Do not move the game camera, allocate nodes, dismiss site dialogs, or
  override a later user action. Cancel alignment on subsequent trusted
  site input, mode change, invalid layout, or timeout.

## Implementation

Convert the sampled game registration and captured site registration
to logical viewport coordinates. The measured site wheel response is
`scale *= exp(-deltaY * 0.001)`. Standard camera drags translate the
site by their logical-pixel displacement. Plan a bounded wheel and drag
sequence around a clear stage location.

The renderer's current frame, revision, and explicit request ID must
match before each gesture sequence. Predicted camera geometry is only
a search seed; register a fresh site image and confirm its fingerprint
before completing alignment. No game input or engine internals are used.

Keep one geometry-only camera seed across presentation revisions.
Discard source images and projections on real revisions as before.
Clear all camera state on navigation, game loss, or native resize.
Pre-register the hidden site once in ordinary Actual allocation so an
initial switch need not perform a global registration on demand.

## Verification

Test logical scaling, pan and zoom prediction, bounds, missing current
frames, input/visual separation, request cancellation and stale frames.
Use disposable WebKit and real-site fixtures. The real game tree remains
read-only during validation.
