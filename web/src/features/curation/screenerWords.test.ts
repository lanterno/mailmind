import { describe, expect, it } from "vitest";
import { decisionWords } from "./screenerWords";

describe("what the Screener says of a decision", () => {
  it("calls a person by their first name", () => {
    expect(decisionWords("block", "Lin Mori", "lin@example.test")).toBe("Screened out Lin");
    expect(decisionWords("keep", "Lin Mori", "lin@example.test")).toBe("Let in Lin");
  });

  it("calls an organisation by its whole name", () => {
    expect(decisionWords("keep", "Thimble & Co", "orders@thimble.example.test")).toBe("Let in Thimble & Co");
    expect(decisionWords("block", "Parcel Service", "tracking@parcel.example.test")).toBe("Screened out Parcel Service");
    // Its address carries the last word of its name: never "Screened out Guild".
    expect(decisionWords("block", "Guild Gazette", "gazette@example.test")).toBe("Screened out Guild Gazette");
  });

  it("calls one with no name by their whole address, never its part before the @ alone", () => {
    expect(decisionWords("block", "", "lin@example.test")).toBe("Screened out lin@example.test");
    expect(decisionWords("keep", null, "lin@example.test")).toBe("Let in lin@example.test");
    expect(decisionWords("keep", "lin@example.test", "lin@example.test")).toBe("Let in lin@example.test");
  });
});
