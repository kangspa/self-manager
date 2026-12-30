import { lazy, Suspense } from "react";
import { BlockNoteSchema, defaultBlockSpecs, defaultStyleSpecs } from "@blocknote/core";
import { createReactBlockSpec } from "@blocknote/react";

// The blocks and styles the rich-text editor knows (components/RichEditor).

// The AI note block shows the note itself (recording, minutes, transcript).
const AiNote = lazy(() => import("../features/work/AiNote").then((m) => ({ default: m.AiNoteById })));
const AiNoteBlock = createReactBlockSpec(
  { type: "aiNote", propSchema: { meetingId: { default: 0 } }, content: "none" },
  {
    render: ({ block }) => (
      <div className="rich-ai-note" contentEditable={false}>
        <Suspense fallback={<div className="ai-note ai-note-wait faint small">AI 노트 불러오는 중…</div>}>
          <AiNote id={Number(block.props.meetingId)} />
        </Suspense>
      </div>
    ),
  },
);
// The block types this editor knows: BlockNote's own plus "aiNote".
// The background first = outermost: bold inside a highlighted phrase must not cut its background in three.
const { backgroundColor, ...otherStyles } = defaultStyleSpecs;
export const schema = BlockNoteSchema.create({ blockSpecs: { ...defaultBlockSpecs, aiNote: AiNoteBlock() }, styleSpecs: { backgroundColor, ...otherStyles } });
