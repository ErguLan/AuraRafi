# Native UI craftsmanship

Use the full design and inspection tool set needed for the complete interface; no harness turn, tool-count or result-size ceiling applies by default. Request `detail="full"` or `scene_inspect` when exact properties matter.

Use this skill when the task mentions HUD, menus, panels, overlays or interface.

- Design on an 8 px grid: body 13/20, titles 15/22, meta 11/14, weights
  400/500/600. Do not use more than three sizes in one view.
- Use the editor token palette. Reserve the warm accent for actions and the
  active state; use blue for "agent controls the environment" and amber for
  "agent is waiting". Never encode state with color alone.
- Prefer spacing and weight over nested boxes. A closed activity group is one
  row; tool details expand only when needed.
- Keep a single reading axis: constrain long text, align the user turn to the
  start, and keep the transcript within a bounded column.
- Every visible string uses i18n keys in EN and ES. Every interactive control
  has a role, label, focus and keyboard path.
- The preview lease must be visible: a 1 px gutter, a status chip and a
  "take control" action that pauses the agent instead of killing the run.
- Verify with a real capture; do not claim a visual result without one.
