import { describe, expect, it } from "vitest";
import * as f from "./format";

describe("format", () => {
  it("scores and percentages", () => {
    expect(f.score(0.80612)).toBe("0.806");
    expect(f.score(null)).toBe("-");
    expect(f.percent(0.996)).toBe("100%");
    expect(f.percent(0.104)).toBe("10%");
    expect(f.percent(Number.NaN)).toBe("-");
  });

  it("clock matches the CLI", () => {
    expect(f.clock(0)).toBe("00:00.0");
    expect(f.clock(2500)).toBe("00:02.5");
    expect(f.clock(65_040)).toBe("01:05.0");
    expect(f.clock(3_725_000)).toBe("1:02:05.0");
    expect(f.clock(-5)).toBe("00:00.0");
  });

  it("pose", () => {
    expect(f.pose({ yaw: 22.4, pitch: -11.2, roll: -5.6 })).toBe("+22/-11/-6");
    expect(f.pose({ yaw: 0.2, pitch: 0, roll: 0 })).toBe("0/0/0");
    expect(f.pose(null)).toBe("-");
    expect(f.poseHint({ yaw: 30, pitch: -20, roll: 2 })).toBe("turned right, tilted down");
    expect(f.poseHint({ yaw: -3, pitch: 4, roll: 1 })).toBe("frontal");
  });

  it("errors from commands, exceptions and strings", () => {
    const e = { kind: "unreachable", status: null, code: null, message: "cannot connect" };
    expect(f.errorMessage(e)).toBe("cannot connect");
    expect(f.isUnreachable(e)).toBe(true);
    expect(f.isUnreachable({ ...e, kind: "api" })).toBe(false);
    expect(f.errorMessage(new Error("boom"))).toBe("boom");
    expect(f.errorMessage("plain")).toBe("plain");
    expect(f.errorMessage(42)).toBe("unknown error");
  });

  it("jobs", () => {
    expect(f.jobKind("refresh_prototypes")).toBe("Prototype refresh");
    expect(f.jobKind("other")).toBe("other");
    expect(f.jobProgress({ state: "running", progress: 0.456 })).toBe(46);
    expect(f.jobProgress({ state: "running", progress: null })).toBeNull();
    expect(f.jobProgress({ state: "succeeded", progress: null })).toBe(100);
    expect(f.jobProgress({ state: "running", progress: 3 })).toBe(100);
  });

  it("tags and metadata", () => {
    expect(f.parseTags(" staff, , visitor,staff ")).toEqual(["staff", "visitor"]);
    expect(f.parseMetadata("")).toEqual({ ok: true, value: {} });
    expect(f.parseMetadata('{"badge": 12}')).toEqual({ ok: true, value: { badge: 12 } });
    expect(f.parseMetadata("[1]").ok).toBe(false);
    expect(f.parseMetadata("{oops").ok).toBe(false);
  });

  it("times", () => {
    const now = new Date("2026-12-20T12:00:00Z");
    expect(f.ago("2026-12-20T11:59:58Z", now)).toBe("just now");
    expect(f.ago("2026-12-20T11:58:00Z", now)).toBe("2 min ago");
    expect(f.ago("2026-12-18T12:00:00Z", now)).toBe("2 d ago");
    expect(f.uptime(42)).toBe("42s");
    expect(f.uptime(3 * 3600 + 120)).toBe("3h 2m");
    expect(f.uptime(2 * 86400 + 3600)).toBe("2d 1h");
    expect(f.dateTime("not a date")).toBe("not a date");
  });

  it("files", () => {
    expect(f.baseName("/home/op/door cam/a.JPG")).toBe("a.JPG");
    expect(f.mediaKind("/x/a.JPG")).toBe("image");
    expect(f.mediaKind("lobby.mkv")).toBe("video");
    expect(f.mediaKind("notes.txt")).toBeNull();
  });
});
