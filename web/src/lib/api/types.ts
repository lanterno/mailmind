// The API's answers and bodies by path, from schema.gen.ts, which `just gen-api` writes from the server's schemas (its OpenAPI
// document). A path is here only if its route answers JSON: a file, a document or a stream (the mail frame, an attachment, the
// event stream, the export) has no JSON type to misuse.
import type { Calls } from "../contract";
import type { components, paths } from "./schema.gen";

type ApiPath = keyof paths & `/api/${string}`;

type JsonOf<Response> = Response extends { content: { "application/json": infer Json } } ? Json : never;

// What a route answers when it can, as its schema says: a union where it varies by branch. A failure is no 200: it comes to the
// caller as an ApiError (client.ts), the problem document it answered. A call of the core's contract answers in the contract's
// own types (`Calls`).
type Answers<Method extends "get" | "post"> = {
  [P in Exclude<ApiPath, keyof Calls> as [JsonOf<NonNullable<paths[P][Method]>["responses"][200]>] extends [never] ? never : P]:
    JsonOf<NonNullable<paths[P][Method]>["responses"][200]>;
};

export type GetAnswers = Answers<"get">;
export type PostAnswers = Answers<"post"> & { [P in keyof Calls]: Calls[P]["answers"] };

// What a POST's body may say, as its schema says, or the contract. A field the body leaves out is the use case's to word.
export type PostBodies = {
  [P in keyof Answers<"post">]: NonNullable<NonNullable<paths[P]["post"]>["requestBody"]> extends { content: { "application/json": infer Body } } ? Body : never;
} & { [P in keyof Calls]: Calls[P]["asks"] };

// The closed sets the server takes and answers with, each declared once there, in the constant its use case checks against. The
// page's words for one are a `Record<Set, string>`, in the order its menu offers them, so tsc fails when the server adds or drops
// a member and the page hasn't followed. The page keeps no list of its own.
type Schemas = components["schemas"];
export type DraftTone = Schemas["DraftTone"];
export type RewriteOp = Schemas["RewriteOp"];
export type PlanVerb = Schemas["PlanVerb"];
export type Verdict = Schemas["Verdict"];
export type RuleChange = Schemas["RuleChange"];
export type BlockScope = Schemas["BlockScope"];
export type UnsubMethod = Schemas["UnsubMethod"];
export type RsvpDecision = Schemas["RsvpDecision"];
export type ComposeMode = Schemas["ComposeMode"];
export type DocumentKind = Schemas["DocumentKind"];
export type ArchiveFormat = Schemas["ArchiveFormat"];
export type Density = Schemas["Density"];
export type AiProvider = Schemas["AiProvider"];
export type AccountType = Schemas["AccountType"];
export type SignInWith = Schemas["SignInWith"];
export type CredentialStyle = Schemas["CredentialStyle"];
export type AiOff = Schemas["AiOff"];
export type AiStatus = Schemas["AiStatus"];
export type Theme = Schemas["Theme"];
export type ReadWidth = Schemas["ReadWidth"];
export type ReadSize = Schemas["ReadSize"];
export type ReadFont = Schemas["ReadFont"];
export type MailColors = Schemas["MailColors"];
export type SearchScope = Schemas["SearchScope"];
export type PictureType = Schemas["PictureType"];
export type Snippet = Schemas["Snippet"];
export type SnippetVerb = Schemas["SnippetVerb"];
export type DocumentGrouping = Schemas["DocumentGrouping"];
export type ReplyDraft = Schemas["ReplyDraft"];
