---
task_uid: "01m9nmeae761ebvtmwtfe6k4cm"
task: "T536"
rev: 2
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "After a Gap resume, a size-changing resize that the client sent before the cut and the resume replays sets its size and leaves the redraw owed. The client's next resize to the current size then toggles the window size, and a shell trapping WINCH prints its marker for it: pty_resume test replayed_resize_leaves_the_owed_redraw (fails before the fix)"
    required: true
    manual: false
---

# Overflow redraw: only a same-size resize takes the owed toggle; replayed resizes don't (Mac T2478)

T2333 review F4 (medium), a Known limit on its C3: a resize replayed from before the dropped link can take the owed overflow redraw, so the client's later same-size resize sends no second SIGWINCH. Only a resize to the current size takes the owed toggle. The test goes in T2333's tests/pty_resume.rs to reuse its cut-link and WINCH helpers, since T2351 claims tests/common. It must compile against the base (post-T2333) API.
Requested by helium's lead (T901 = Mac T2333), 12-10 19:55Z.
