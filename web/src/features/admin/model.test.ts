import { describe, expect, it } from "vitest";
import { LIMITS } from "../../lib/api/limits.gen";
import { dollars, fullness, limitFrom, limitShown, mailState, retentionFrom, roomLeft, spentToday } from "./model";

const GB = 1 << 30;

describe("how a person stands, in words", () => {
  it("says dollars with cents only where there are some", () => {
    expect(dollars(15)).toBe("$15");
    expect(dollars(2.5)).toBe("$2.50");
    expect(dollars(0)).toBe("$0");
  });

  it("says the room a person's mail has left, or that it has no limit of its own", () => {
    expect(roomLeft({ used_bytes: GB, quota_bytes: 5 * GB })).toBe("4.0 GB left of 5.0 GB");
    expect(roomLeft({ used_bytes: 6 * GB, quota_bytes: 5 * GB })).toBe("0 B left of 5.0 GB");
    expect(roomLeft({ used_bytes: 0, quota_bytes: null })).toBe("No limit (0 B used)");
    expect(roomLeft({ used_bytes: 2048, quota_bytes: null })).toBe("No limit (2 KB used)");
  });

  it("measures how full a person's mail is only against a limit", () => {
    expect(fullness({ used_bytes: GB, quota_bytes: 4 * GB })).toBe(0.25);
    expect(fullness({ used_bytes: 9 * GB, quota_bytes: 4 * GB })).toBe(1);
    expect(fullness({ used_bytes: GB, quota_bytes: null })).toBeNull();
  });

  it("says whether a person's mail is open here, syncing, or disabled in the mail server", () => {
    expect(mailState({ disabled: false, opened: true, sync_healthy: true })).toBe("Open");
    expect(mailState({ disabled: false, opened: true, sync_healthy: null })).toBe("Open");
    expect(mailState({ disabled: false, opened: true, sync_healthy: false })).toBe("Open, a sync is failing");
    expect(mailState({ disabled: false, opened: false, sync_healthy: null })).toBe("Not open now");
    expect(mailState({ disabled: true, opened: true, sync_healthy: true })).toBe("Disabled in Stalwart");
  });

  it("says what a person spent on AI today against their limit, or that it isn't known while their mail is shut", () => {
    expect(spentToday({ ai_spent_today_micros: 420_000, ai_daily_limit_usd: 15 })).toBe("$0.42 of $15");
    expect(spentToday({ ai_spent_today_micros: 0, ai_daily_limit_usd: 2.5 })).toBe("$0 of $2.50");
    expect(spentToday({ ai_spent_today_micros: null, ai_daily_limit_usd: 15 })).toBe("Not known while their mail isn’t open");
  });

  it("starts a person's limit field empty where they have the install's default", () => {
    expect(limitShown({ ai_daily_limit_usd: 15 }, 15)).toBe("");
    expect(limitShown({ ai_daily_limit_usd: 40 }, 15)).toBe("40");
  });
});

describe("what the admin types", () => {
  it("reads a daily limit as dollars to the cent, and nothing as the install's default", () => {
    expect(limitFrom("")).toEqual({ ok: true, value: null });
    expect(limitFrom("   ")).toEqual({ ok: true, value: null });
    expect(limitFrom("20")).toEqual({ ok: true, value: 20 });
    expect(limitFrom(" $12.5 ")).toEqual({ ok: true, value: 12.5 });
    expect(limitFrom("3.333")).toEqual({ ok: true, value: 3.33 });
    expect(limitFrom(String(LIMITS.ai_daily_limit_usd))).toEqual({ ok: true, value: LIMITS.ai_daily_limit_usd });
  });

  it("refuses a limit at or under nothing, past the server's most, or not a number, in the server's terms", () => {
    for (const typed of ["0", "-5", "0.001", String(LIMITS.ai_daily_limit_usd + 1), "ten", "1e999", "40e", "-", "1e-"]) {
      const read = limitFrom(typed);
      expect(read.ok, typed).toBe(false);
      if (!read.ok) expect(read.why).toBe(`A daily AI limit is a number of dollars above 0 and at most ${LIMITS.ai_daily_limit_usd}.`);
    }
  });

  it("reads the waiting period as whole days within the server's fewest and most", () => {
    expect(retentionFrom(String(LIMITS.retention_days_fewest))).toEqual({ ok: true, value: LIMITS.retention_days_fewest });
    expect(retentionFrom(" 30 ")).toEqual({ ok: true, value: 30 });
    expect(retentionFrom(String(LIMITS.retention_days_most))).toEqual({ ok: true, value: LIMITS.retention_days_most });
    for (const typed of [String(LIMITS.retention_days_fewest - 1), "3", "0", String(LIMITS.retention_days_most + 1), "7.5", "-7", "", "a week"]) {
      const read = retentionFrom(typed);
      expect(read.ok, typed).toBe(false);
      if (!read.ok) expect(read.why).toContain(`at least ${LIMITS.retention_days_fewest} days`);
    }
  });

  it("holds the waiting period to at least a week, as the server does", () => {
    expect(LIMITS.retention_days_fewest).toBe(7);
  });
});
