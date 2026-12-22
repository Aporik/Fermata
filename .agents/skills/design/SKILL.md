---
name: design
description: Emil Kowalski desktop UI research, design and review for WebViews, components, layout, gestures, animation and visual polish.
---

# Desktop UI

Follow [docs/design.md](../../../docs/design.md) first (including the under-300 ms motion cap). Fermata uses Solid 2, `@ui-sdk/solid`, and CSS Modules; treat any React, Base UI, Sonner, Motion, or Tailwind snippets in references as conceptual examples only.

Start with the single closest guide. Resolve paths relative to the document that mentions them. Read extra guides, recipes or catalogs only for a specific remaining question. Topic names are local references. If asked which workflow fits, recommend one after checking its guide.

Preserve keyboard access, visible focus and reduced motion. Avoid delays in frequent actions. Check interruption and realistic content. Respect project conventions and host permissions for dependencies, delegation and browser use.

- Research how other products solve a UI problem before designing → [ui-research](references/ui-research/guide.md)
- Compare interactive UI variants → [prototype](references/prototype/guide.md)
- Apple-inspired web UI and motion → [apple-design](references/apple-design/guide.md)
- Build transitions and single animations → [animate](references/animate/guide.md)
- Coordinate multiple elements and stagger → [choreograph](references/choreograph/guide.md)
- Drag, swipe and snap interactions → [gestures](references/gestures/guide.md)
- Diagnose dropped frames → [animation-performance](references/animation-performance/guide.md)
- Identify a motion effect by description → [animation-vocabulary](references/animation-vocabulary/guide.md)
- Stress-test extreme content and empty states → [break-ui](references/break-ui/guide.md)
- Diagnose jumping layouts → [fix-layout-shift](references/fix-layout-shift/guide.md)
- Test interruption and reversal → [interrupt-ui](references/interrupt-ui/guide.md)
- Review motion changes → [review-animations](references/review-animations/guide.md)
- Audit motion across a codebase → [improve-animations](references/improve-animations/guide.md)
- Find missing feedback → [find-animation-opportunities](references/find-animation-opportunities/guide.md)
- Remove unnecessary motion → [remove-animations](references/remove-animations/guide.md)
- Capture design preferences → [learn-taste](references/learn-taste/guide.md)

For general component work or a specific technique, choose one section below.

- [Component Building Principles, The Sonner Principles (Building Loved Components)](references/components.md)
- [The Animation Decision Framework, Spring Animations, Stagger Animations](references/motion.md)
- [CSS Transform Mastery, clip-path for Animation](references/css.md)
- [Gesture and Drag Interactions, Accessibility](references/interaction.md)
- [Performance Rules, Debugging Animations](references/performance.md)
- [Core Philosophy, Review Format, Review Checklist](references/review.md)
