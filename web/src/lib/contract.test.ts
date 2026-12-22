// The calls of the core's contract are the paths the routes' schema document leaves to it: there the document says no more
// of a body than that the contract does. Checked by tsc, which `just check-web` runs over the tests too.
import { describe, expectTypeOf, it } from "vitest";
import type { paths } from "./api/schema.gen";
import type { PostAnswers, PostBodies } from "./api/types";
import type { Calls, Command, CommandDone, FilingVerb, MessageCopy, MessageRow, SnoozePreset } from "./contract";
import type { Copy } from "./copy";

// The paths whose body the document doesn't say, which reads as `unknown`, and those whose answer it doesn't.
type Json<Body> = { content: { "application/json": Body } };
type UnsaidIn<Said> = Said extends Json<infer Body> ? (unknown extends Body ? true : false) : false;
type Asks = { [P in keyof paths]: paths[P] extends { post: { requestBody: infer Said } } ? (UnsaidIn<Said> extends true ? P : never) : never }[keyof paths];
type Answers = { [P in keyof paths]: paths[P] extends { post: { responses: { 200: infer Said } } } ? (UnsaidIn<Said> extends true ? P : never) : never }[keyof paths];

describe("the contract's calls", () => {
  it("are the paths the schema document leaves to the contract, but that a view let go answers null, as it says", () => {
    expectTypeOf<Asks>().toEqualTypeOf<keyof Calls>();
    expectTypeOf<Answers>().toEqualTypeOf<Exclude<keyof Calls, "/api/view/close">>();
  });

  it("are posted and answered in the contract's own types", () => {
    expectTypeOf<PostBodies["/api/command"]>().toEqualTypeOf<Command>();
    expectTypeOf<PostAnswers["/api/command"]>().toEqualTypeOf<CommandDone>();
    expectTypeOf<PostAnswers["/api/view/row"]>().toEqualTypeOf<MessageRow>();
  });

  it("name a copy as the page holds one", () => {
    expectTypeOf<MessageCopy>().toEqualTypeOf<Copy>();
  });
});

describe("a command", () => {
  it("takes only what the core's closed sets hold", () => {
    expectTypeOf<Extract<Command, { command: "file" }>["verb"]>().toEqualTypeOf<FilingVerb>();
    expectTypeOf<{ command: "file"; verb: "rename"; rows: [] }>().not.toExtend<Command>();
    expectTypeOf<{ command: "flag"; flag: "deleted"; on: true; rows: [] }>().not.toExtend<Command>();
    expectTypeOf<{ command: "snooze"; rows: []; when: { preset: "someday" } }>().not.toExtend<Command>();
  });

  it("snoozes till the times a person may pick, and an AI plan too", () => {
    expectTypeOf<Extract<PostAnswers["/api/ai/do-plan"], { intent: "act" }>["snooze_preset"]>().toEqualTypeOf<SnoozePreset>();
  });
});
