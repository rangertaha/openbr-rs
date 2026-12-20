import { describe, expect, it } from "vitest";
import { distinct, matches, prepend, summary } from "./audit";
import type { AuditEntry } from "./types";

describe("audit", () => {
  const e = (seq: number, action: string, operator = "op", client = "openbr-cli"): AuditEntry => ({
    seq, time: "2026-12-20T03:53:30.532Z", client, operator, uid: 1000, pid: 1, action, target: "lobby", source: "door.jpg", detail: { gallery: "lobby", faces: [1, 2] },
  });

  it("filters on the client side", () => {
    const f = { operator: "", client: "", text: "" };
    expect(matches(e(1, "recognize"), f)).toBe(true);
    expect(matches(e(1, "recognize", "Alice"), { ...f, operator: "ali" })).toBe(true);
    expect(matches(e(1, "recognize"), { ...f, client: "openbr-desktop" })).toBe(false);
    expect(matches(e(1, "recognize"), { ...f, text: "DOOR" })).toBe(true);
    expect(matches(e(1, "recognize"), { ...f, text: "gallery" })).toBe(true);
    expect(matches(e(1, "recognize"), { ...f, text: "nothing" })).toBe(false);
  });

  it("prepends only newer entries", () => {
    const list = [e(3, "a"), e(2, "b")];
    expect(prepend(list, [e(2, "b"), e(4, "c"), e(5, "d")]).map((x) => x.seq)).toEqual([5, 4, 3, 2]);
    expect(prepend(list, [e(1, "x")])).toBe(list);
  });

  it("lists distinct values and summarizes details", () => {
    expect(distinct([e(1, "b"), e(2, "a"), e(3, "b")], "action")).toEqual(["a", "b"]);
    expect(summary({ gallery: "lobby", empty: "", none: null, n: 3 })).toBe("gallery=lobby n=3");
    expect(summary(null)).toBe("");
    expect(summary({ long: "x".repeat(80) })).toHaveLength(65);
  });
});
