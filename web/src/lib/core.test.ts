// The core's contract and the routes' schema document say the same rows. These are checked by tsc, which `just check-web`
// runs over the tests too: a field the core adds to `MessageRow` fails here until api/openapi.json says it as well.
import { describe, expectTypeOf, it } from "vitest";
import type { components } from "./api/schema.gen";
import type { PostAnswers } from "./api/types";
import type { Addressee, MessageRow, ViewBatch } from "./core";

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
