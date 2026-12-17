import { assign, fromPromise, setup } from "xstate";

// docs-snippet:start xstate-machine
/** Editing → Saving → Saved for 2 s → Editing; a failed save returns to Editing. */
export const noteMachine = setup({
  types: {
    context: {} as { text: string },
    events: {} as { type: "EDIT"; text: string } | { type: "SAVE" },
  },
  actors: { save: fromPromise<void, { text: string }>(() => Promise.resolve()) },
}).createMachine({
  initial: "editing",
  context: { text: "" },
  states: {
    editing: {
      on: {
        EDIT: { actions: assign({ text: ({ event }) => event.text }) },
        SAVE: { target: "saving" },
      },
    },
    saving: {
      invoke: {
        src: "save",
        input: ({ context }) => ({ text: context.text }),
        onDone: "saved",
        onError: "editing",
      },
    },
    saved: { after: { 2000: "editing" } },
  },
});
// docs-snippet:end xstate-machine
