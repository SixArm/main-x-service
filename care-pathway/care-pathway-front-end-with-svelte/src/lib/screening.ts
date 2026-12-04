// Pure helpers for TI-5: client-side measure draft validation + run-chart
// SVG layout geometry. No DOM, no fetch, safe to unit-test under Vitest.

import type { Instrument, MeasurePayload, RunChartData } from "#lib/api/tba.js";

/** Editable draft values bound to the measure form on `/board`. */
export interface MeasureDraft {
  instancePid: string;
  instrumentId: string;
  name: string;
  valueNumeric: string | number | null | undefined;
  valueText: string;
  unit: string;
  recordedOn: string;
}

export type MeasureValidation =
  { ok: true; payload: MeasurePayload } | { ok: false; error: string };

/**
 * Validate a measure draft before posting to `POST /api/instances/{pid}/measures`.
 *
 * When a catalogued `instrument` is selected, a finite total score inside
 * `[instrument.min, instrument.max]` is required and `name` may be omitted
 * (the server defaults it to `instrument.name`). The server stays
 * authoritative.
 */
export function validateMeasureDraft(
  draft: MeasureDraft,
  instrument: Instrument | null,
): MeasureValidation {
  if (!draft.instancePid.trim()) {
    return { ok: false, error: "Select an instance first." };
  }

  const rawScore =
    draft.valueNumeric === null || draft.valueNumeric === undefined
      ? ""
      : String(draft.valueNumeric).trim();
  let numericValue: number | null = null;
  if (rawScore !== "") {
    const parsed = Number(rawScore);
    if (!Number.isFinite(parsed)) {
      return { ok: false, error: "Score must be a valid number." };
    }
    numericValue = parsed;
  }

  const trimmedName = draft.name.trim();
  const trimmedText = draft.valueText.trim();
  const trimmedUnit = draft.unit.trim();
  const trimmedDate = draft.recordedOn.trim();

  if (instrument) {
    if (numericValue === null) {
      return {
        ok: false,
        error: `Total score is required for ${instrument.name}.`,
      };
    }
    if (numericValue < instrument.min || numericValue > instrument.max) {
      return {
        ok: false,
        error: `Score ${numericValue} is outside the valid range ${instrument.min}–${instrument.max} for ${instrument.name}.`,
      };
    }
    const payload: MeasurePayload = {
      instrument: instrument.id,
      value_numeric: numericValue,
      value_text: trimmedText || null,
      unit: trimmedUnit || null,
      recorded_on: trimmedDate || null,
    };
    if (trimmedName) {
      payload.name = trimmedName;
    }
    return { ok: true, payload };
  }

  if (!trimmedName) {
    return {
      ok: false,
      error: "Measure name is required when no instrument is selected.",
    };
  }
  if (numericValue === null && !trimmedText) {
    return { ok: false, error: "Enter a numeric score or a text value." };
  }
  return {
    ok: true,
    payload: {
      name: trimmedName,
      value_numeric: numericValue,
      value_text: trimmedText || null,
      unit: trimmedUnit || null,
      recorded_on: trimmedDate || null,
      instrument: null,
    },
  };
}

/** Human-readable label that always keeps the machine design token visible. */
export function designLabelText(design: string): string {
  const token = design.trim();
  if (token === "uncontrolled_before_after") {
    return "Uncontrolled before/after (uncontrolled_before_after)";
  }
  return token || "uncontrolled_before_after";
}

export interface RunChartMargin {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

export interface PlottedPeriodPoint {
  period: string;
  x: number;
  /** `null` when suppressed or unmeasured (`positive_share` absent). */
  y: number | null;
  uclY: number | null;
  lclY: number | null;
  suppressed: boolean;
  specialCause: boolean;
  attritionBias: boolean;
  positiveShare: number | null;
  responseRate: number | null;
  eligible: number | null;
  measured: number | null;
  unmeasured: number | null;
  positive: number | null;
  reason: string | null;
  attritionNote: string | null;
}

export interface LimitSegment {
  x1: number;
  x2: number;
  y: number;
}

export interface RunChartGeometry {
  width: number;
  height: number;
  margin: RunChartMargin;
  plotWidth: number;
  plotHeight: number;
  centerLineY: number | null;
  points: PlottedPeriodPoint[];
  /** Polyline path segments connecting consecutive plotted (unsuppressed) points. */
  sharePath: string;
  uclSegments: LimitSegment[];
  lclSegments: LimitSegment[];
}

function shareToY(
  value: number,
  marginTop: number,
  plotHeight: number,
): number {
  const clamped = Math.max(0, Math.min(1, value));
  return marginTop + (1 - clamped) * plotHeight;
}

/**
 * Lay out the T-15d Shewhart p-chart run chart onto fixed SVG coordinates.
 *
 * Suppressed periods never plot at `0%` (`y: null`); instead they keep their
 * chronological X slot so gaps remain visible and honest.
 */
export function runChartGeometry(
  chart: RunChartData,
  width = 680,
  height = 260,
): RunChartGeometry {
  const margin: RunChartMargin = { top: 20, right: 24, bottom: 44, left: 52 };
  const plotWidth = Math.max(1, width - margin.left - margin.right);
  const plotHeight = Math.max(1, height - margin.top - margin.bottom);
  const periods = chart.periods;
  const n = periods.length;
  const stepX = n > 0 ? plotWidth / n : plotWidth;
  const halfStep = Math.max(6, Math.min(28, stepX * 0.42));

  const centerLineY =
    chart.center_line !== null && Number.isFinite(chart.center_line)
      ? shareToY(chart.center_line, margin.top, plotHeight)
      : null;

  const points: PlottedPeriodPoint[] = [];
  const uclSegments: LimitSegment[] = [];
  const lclSegments: LimitSegment[] = [];
  const pathParts: string[] = [];
  let inRun = false;

  for (let i = 0; i < n; i++) {
    const p = periods[i]!;
    const x =
      n === 1 ? margin.left + plotWidth / 2 : margin.left + (i + 0.5) * stepX;

    const positiveShare =
      !p.suppressed &&
      p.positive_share !== undefined &&
      p.positive_share !== null &&
      Number.isFinite(p.positive_share)
        ? p.positive_share
        : null;
    const responseRate =
      !p.suppressed &&
      p.response_rate !== undefined &&
      p.response_rate !== null &&
      Number.isFinite(p.response_rate)
        ? p.response_rate
        : null;

    const y =
      positiveShare !== null
        ? shareToY(positiveShare, margin.top, plotHeight)
        : null;

    const uclY =
      !p.suppressed && p.ucl !== undefined && Number.isFinite(p.ucl)
        ? shareToY(p.ucl, margin.top, plotHeight)
        : null;
    const lclY =
      !p.suppressed && p.lcl !== undefined && Number.isFinite(p.lcl)
        ? shareToY(p.lcl, margin.top, plotHeight)
        : null;

    if (uclY !== null) {
      uclSegments.push({ x1: x - halfStep, x2: x + halfStep, y: uclY });
    }
    if (lclY !== null) {
      lclSegments.push({ x1: x - halfStep, x2: x + halfStep, y: lclY });
    }

    if (y !== null) {
      pathParts.push(`${inRun ? "L" : "M"} ${x.toFixed(1)} ${y.toFixed(1)}`);
      inRun = true;
    } else {
      inRun = false;
    }

    points.push({
      period: p.period,
      x,
      y,
      uclY,
      lclY,
      suppressed: p.suppressed,
      specialCause: !p.suppressed && Boolean(p.special_cause),
      attritionBias: !p.suppressed && Boolean(p.attrition_bias_flag),
      positiveShare,
      responseRate,
      eligible: !p.suppressed ? (p.eligible ?? null) : null,
      measured: !p.suppressed ? (p.measured ?? null) : null,
      unmeasured: !p.suppressed ? (p.unmeasured ?? null) : null,
      positive: !p.suppressed ? (p.positive ?? null) : null,
      reason: p.suppressed ? (p.reason ?? null) : null,
      attritionNote:
        !p.suppressed && p.attrition_bias_flag
          ? (p.attrition_note ?? null)
          : null,
    });
  }

  return {
    width,
    height,
    margin,
    plotWidth,
    plotHeight,
    centerLineY,
    points,
    sharePath: pathParts.join(" "),
    uclSegments,
    lclSegments,
  };
}
