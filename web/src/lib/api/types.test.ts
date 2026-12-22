// What types.ts makes of the schemas. These are checked by tsc, which `just check-web` runs over the tests too.
import { describe, expectTypeOf, it } from "vitest";
import type { BlockScope, ComposeMode, DocumentKind, DraftTone, GetAnswers, PlanVerb, PostAnswers, PostBodies, RewriteOp, RsvpDecision, RuleChange, Verdict } from "./types";

describe("the API's types", () => {
  it("give a file, a document or a stream no JSON to read", () => {
    expectTypeOf<"/api/events" | "/api/export" | "/api/export/archive" | "/api/message/body.html" | "/api/message/attachment">().not.toExtend<keyof GetAnswers>();
    expectTypeOf<"/api/message/body">().toExtend<keyof GetAnswers>();
  });

  it("hold only the API's paths, each by its method", () => {
    expectTypeOf<keyof GetAnswers>().toExtend<`/api/${string}`>();
    expectTypeOf<"/api/sweep">().toExtend<keyof PostAnswers>();
    expectTypeOf<"/api/sweep">().not.toExtend<keyof GetAnswers>();
  });

  it("hold no refusal: a failure is a problem document at a status of its own, never a 200", () => {
    type Any<A> = A[keyof A];
    expectTypeOf<Extract<Any<GetAnswers> | Any<PostAnswers>, { ok: false }>>().toBeNever();
  });

  it("give a POST's body what its model reads", () => {
    expectTypeOf<PostBodies["/api/ai/draft-reply"]>().toExtend<{ key?: number | null; folder?: string | null; tone?: string | null }>();
    expectTypeOf<{ key: 1; folder: "INBOX"; tone: "warm" }>().toExtend<PostBodies["/api/ai/draft-reply"]>();
  });

  it("name a message by its key and a copy by its key and folder, and nothing by a pk", () => {
    expectTypeOf<PostBodies["/api/invite/rsvp"]>().toExtend<{ key: number; folder?: string | null; uid?: number | null }>();
    expectTypeOf<{ pk: 1 }>().not.toExtend<PostBodies["/api/invite/rsvp"]>();
    expectTypeOf<"/api/message/{pk}/body">().not.toExtend<keyof GetAnswers>();
    expectTypeOf<"pk">().not.toExtend<keyof GetAnswers["/api/message/body"]>();
  });
});

describe("the closed sets", () => {
  type Said<P extends keyof PostBodies, F extends keyof PostBodies[P]> = NonNullable<PostBodies[P][F]>;

  it("are what a request may name, and nothing else", () => {
    expectTypeOf<Said<"/api/ai/draft-reply", "tone">>().toEqualTypeOf<DraftTone>();
    expectTypeOf<Said<"/api/ai/rewrite", "op">>().toEqualTypeOf<RewriteOp>();
    expectTypeOf<Said<"/api/rules", "verdict">>().toEqualTypeOf<RuleChange>();
    expectTypeOf<Said<"/api/cleanup/execute", "block_scope">>().toEqualTypeOf<BlockScope>();
    expectTypeOf<Said<"/api/invite/rsvp", "decision">>().toEqualTypeOf<RsvpDecision>();
    expectTypeOf<Said<"/api/send", "mode">>().toEqualTypeOf<ComposeMode>();
    expectTypeOf<{ verb: "rename" }>().not.toExtend<PostBodies["/api/views"]>();
  });

  it("are what an answer names", () => {
    expectTypeOf<Extract<PostAnswers["/api/ai/do-plan"], { intent: "act" }>["verb"]>().toEqualTypeOf<PlanVerb>();
    expectTypeOf<PostAnswers["/api/ai/do-confirm"]["verb"]>().toEqualTypeOf<PlanVerb>();
    expectTypeOf<GetAnswers["/api/documents"]["docs"][number]["kind"]>().toEqualTypeOf<DocumentKind>();
  });

  it("nest where the server's do: a rule's change is a verdict, its removal, or a shelf life", () => {
    expectTypeOf<Verdict>().toExtend<RuleChange>();
    expectTypeOf<Exclude<RuleChange, Verdict>>().toEqualTypeOf<"remove" | "expire">();
  });
});
