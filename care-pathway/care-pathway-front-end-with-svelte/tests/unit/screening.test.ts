// Unit tests for pure screening and measure-validation helpers (TI-5).

import { describe, expect, it } from "vitest";
import type { Instrument, RunChartData } from "#lib/api/tba.js";
import {
  designLabelText,
  runChartGeometry,
  validateMeasureDraft,
  type MeasureDraft,
} from "#lib/screening.js";

const IPAT: Instrument = {
  id: "ipat",
  name: "Intensive care Psychological Assessment Tool (IPAT)",
  category: "mental_health",
  administration: "clinician",
  min: 0,
  max: 20,
  screen_at: 7,
  citation: "Wade DM et al. Crit Care 2014;18:519",
  licence: "unconfirmed",
  licence_note: "Published in an open-access journal.",
  loinc: null,
};

function baseDraft(overrides: Partial<MeasureDraft> = {}): MeasureDraft {
  return {
    instancePid: "33333333-3333-4333-8333-333333333333",
    instrumentId: "ipat",
    name: "",
    valueNumeric: "8",
    valueText: "",
    unit: "",
    recordedOn: "",
    ...overrides,
  };
}

describe("validateMeasureDraft", () => {
  it("accepts an in-range instrument score and omits a blank name", () => {
    const res = validateMeasureDraft(baseDraft({ valueNumeric: "10" }), IPAT);
    expect(res).toEqual({
      ok: true,
      payload: {
        instrument: "ipat",
        value_numeric: 10,
        value_text: null,
        unit: null,
        recorded_on: null,
      },
    });
  });

  it("refuses below-minimum, above-maximum, and missing scores for catalogued instruments", () => {
    const low = validateMeasureDraft(baseDraft({ valueNumeric: "-1" }), IPAT);
    expect(low.ok).toBe(false);
    if (!low.ok) expect(low.error).toContain("0–20");

    const high = validateMeasureDraft(baseDraft({ valueNumeric: "21" }), IPAT);
    expect(high.ok).toBe(false);
    if (!high.ok) expect(high.error).toContain("21");

    const missing = validateMeasureDraft(baseDraft({ valueNumeric: "" }), IPAT);
    expect(missing.ok).toBe(false);
    if (!missing.ok) expect(missing.error).toContain("Total score is required");
  });

  it("requires name and at least one value for free-named measures", () => {
    const noName = validateMeasureDraft(
      baseDraft({ instrumentId: "", name: "", valueNumeric: "120" }),
      null,
    );
    expect(noName).toEqual({
      ok: false,
      error: "Measure name is required when no instrument is selected.",
    });

    const noValue = validateMeasureDraft(
      baseDraft({
        instrumentId: "",
        name: "Systolic BP",
        valueNumeric: "",
        valueText: "   ",
      }),
      null,
    );
    expect(noValue).toEqual({
      ok: false,
      error: "Enter a numeric score or a text value.",
    });

    const free = validateMeasureDraft(
      baseDraft({
        instrumentId: "",
        name: "Systolic BP",
        valueNumeric: "118",
        unit: "mmHg",
      }),
      null,
    );
    expect(free).toEqual({
      ok: true,
      payload: {
        name: "Systolic BP",
        value_numeric: 118,
        value_text: null,
        unit: "mmHg",
        recorded_on: null,
        instrument: null,
      },
    });
  });
});

describe("designLabelText & runChartGeometry", () => {
  it("always formats the uncontrolled_before_after study-design label", () => {
    expect(designLabelText("uncontrolled_before_after")).toBe(
      "Uncontrolled before/after (uncontrolled_before_after)",
    );
    expect(designLabelText("custom_label")).toBe("custom_label");
  });

  it("keeps suppressed periods unplotted (y = null) and places center line and special-cause flags", () => {
    const chart: RunChartData = {
      design: "uncontrolled_before_after",
      granularity: "month",
      center_line: 0.4,
      periods: [
        {
          period: "2026-01",
          suppressed: false,
          eligible: 10,
          measured: 10,
          unmeasured: 0,
          positive: 6,
          response_rate: 1.0,
          positive_share: 0.6,
          ucl: 0.85,
          lcl: 0.0,
          special_cause: false,
          attrition_bias_flag: false,
        },
        {
          period: "2026-02",
          suppressed: true,
          reason: "withheld: fewer than the minimum cell count",
        },
        {
          period: "2026-03",
          suppressed: false,
          eligible: 12,
          measured: 6,
          unmeasured: 6,
          positive: 1,
          response_rate: 0.5,
          positive_share: 1 / 6,
          ucl: 0.9,
          lcl: 0.2,
          special_cause: true,
          attrition_bias_flag: true,
          attrition_note: "both fell",
        },
      ],
    };

    const geom = runChartGeometry(chart);
    expect(geom.centerLineY).not.toBeNull();
    expect(geom.points).toHaveLength(3);
    expect(geom.points[0]?.y).not.toBeNull();
    expect(geom.points[1]?.suppressed).toBe(true);
    expect(geom.points[1]?.y).toBeNull();
    expect(geom.points[2]?.specialCause).toBe(true);
    expect(geom.points[2]?.attritionBias).toBe(true);
    expect(geom.uclSegments).toHaveLength(2);
    expect(geom.lclSegments).toHaveLength(2);
    // Disjoint segments across suppressed middle bucket (two M commands).
    expect(geom.sharePath.match(/M /g)).toHaveLength(2);
  });

  it("handles an empty period list cleanly", () => {
    const geom = runChartGeometry({
      design: "uncontrolled_before_after",
      granularity: "month",
      center_line: null,
      periods: [],
    });
    expect(geom.points).toEqual([]);
    expect(geom.centerLineY).toBeNull();
    expect(geom.sharePath).toBe("");
  });
});
