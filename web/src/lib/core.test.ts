// The core's contract and the routes' schema document say the same rows, and every command the contract writes is a body its
// route takes. These are checked by tsc, which `just check-web`
// runs over the tests too: a field the core adds to `MessageRow` fails here until api/openapi.json says it as well.
import { describe, expectTypeOf, it } from "vitest";
import type { components } from "./api/schema.gen";
import type { PostAnswers, PostBodies } from "./api/types";
import type { Copy as PageCopy } from "./copy";
import type { Addressee, CommandBody, CommandName, Copy, MessageRow, ViewBatch } from "./core";

type Schemas = components["schemas"];

describe("a held list's rows", () => {
  it("are the contract's MessageRow, as the schema document says them", () => {
    expectTypeOf<Schemas["ViewRow"]>().toEqualTypeOf<MessageRow>();
    expectTypeOf<Schemas["ViewAddressee"]>().toEqualTypeOf<Addressee>();
  });

  it("come in the contract's batch, from each route that sends one", () => {
    expectTypeOf<NonNullable<PostAnswers["/api/view/visible"]["batch"]>>().toExtend<ViewBatch>();
    expectTypeOf<NonNullable<PostAnswers["/api/view/changed"]["batch"]>>().toExtend<ViewBatch>();
    expectTypeOf<NonNullable<PostAnswers["/api/view/open"]["batch"]>>().toExtend<ViewBatch>();
  });
});

describe("the commands the page sends", () => {
  it("each have a route, which takes the command's body as the contract writes it", () => {
    type Taken = { [N in CommandName]: CommandBody<N> extends PostBodies[`/api/command/${N}`] ? true : false };
    expectTypeOf<Taken>().toEqualTypeOf<Record<CommandName, true>>();
    expectTypeOf<CommandBody<"file">>().toExtend<PostBodies["/api/command/file"]>();
    expectTypeOf<CommandBody<"move">>().toExtend<PostBodies["/api/command/move"]>();
    expectTypeOf<CommandBody<"flag">>().toExtend<PostBodies["/api/command/flag"]>();
    expectTypeOf<CommandBody<"snooze">>().toExtend<PostBodies["/api/command/snooze"]>();
    expectTypeOf<CommandBody<"unsnooze">>().toExtend<PostBodies["/api/command/unsnooze"]>();
    expectTypeOf<CommandBody<"mute">>().toExtend<PostBodies["/api/command/mute"]>();
    expectTypeOf<CommandBody<"unmute">>().toExtend<PostBodies["/api/command/unmute"]>();
    expectTypeOf<CommandBody<"reply_later">>().toExtend<PostBodies["/api/command/reply_later"]>();
    expectTypeOf<CommandBody<"dismiss_follow_up">>().toExtend<PostBodies["/api/command/dismiss_follow_up"]>();
    expectTypeOf<CommandBody<"undo">>().toExtend<PostBodies["/api/command/undo"]>();
    expectTypeOf<CommandBody<"retry_change">>().toExtend<PostBodies["/api/command/retry_change"]>();
    expectTypeOf<CommandBody<"discard_change">>().toExtend<PostBodies["/api/command/discard_change"]>();
  });

  it("name a copy as the page holds one", () => {
    expectTypeOf<Copy>().toEqualTypeOf<PageCopy>();
  });
});
