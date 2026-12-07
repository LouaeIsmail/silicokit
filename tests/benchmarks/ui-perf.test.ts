import React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import {
  ScatterPlot,
  VirtualLogStream,
  VirtualTable,
  computeVirtualWindow,
  decimateSeriesLttb,
  type LogLineEntry,
  type ScatterPoint,
  type VirtualColumn,
} from "../../packages/ui/dist/index.js";

/**
 * T15 Frontend Performance Benchmarks (Synthetic Stress Fixtures — clearly labeled, never biological data).
 * Measures real p50 / p95 / max wall-clock latencies on this Apple Silicon host.
 */

interface SyntheticGeneRow {
  id: string;
  symbol: string;
  controlExpr: number;
  predExpr: number;
  lfc: number | null;
}

function summarizeLatencies(samplesMs: number[]) {
  const sorted = [...samplesMs].sort((a, b) => a - b);
  const at = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))] ?? 0;
  return {
    n: sorted.length,
    min_ms: Number((sorted[0] ?? 0).toFixed(3)),
    p50_ms: Number(at(0.5).toFixed(3)),
    p95_ms: Number(at(0.95).toFixed(3)),
    max_ms: Number((sorted[sorted.length - 1] ?? 0).toFixed(3)),
  };
}

function benchmark(iterations: number, fn: () => void) {
  // Warmup
  fn();
  fn();
  const times: number[] = [];
  for (let i = 0; i < iterations; i += 1) {
    const t0 = performance.now();
    fn();
    times.push(performance.now() - t0);
  }
  return summarizeLatencies(times);
}

describe("T15 Frontend UI Virtualization & Decimation Benchmarks (Synthetic Stress Fixtures)", () => {
  it("benchmarks VirtualTable O(1) window & render across 100,000 synthetic rows", () => {
    const ROW_COUNT = 100_000;
    const rows: SyntheticGeneRow[] = new Array<SyntheticGeneRow>(ROW_COUNT);
    for (let i = 0; i < ROW_COUNT; i += 1) {
      rows[i] = {
        id: `ENSG${String(10000000000 + i)}`,
        symbol: `SYN_GENE_${i}`,
        controlExpr: (i % 100) * 0.05,
        predExpr: ((i * 7) % 100) * 0.05,
        lfc: i % 50 === 0 ? null : ((i % 21) - 10) * 0.15,
      };
    }

    const columns: VirtualColumn<SyntheticGeneRow>[] = [
      { key: "id", header: "Feature ID", mono: true, sortable: true, getValue: (r) => r.id },
      { key: "symbol", header: "Symbol", sortable: true, getValue: (r) => r.symbol },
      { key: "controlExpr", header: "Control", align: "right", mono: true, unit: "log1p", getValue: (r) => r.controlExpr },
      { key: "predExpr", header: "Predicted", align: "right", mono: true, unit: "log1p", getValue: (r) => r.predExpr },
      { key: "lfc", header: "LFC", align: "right", mono: true, unit: "log2", getValue: (r) => r.lfc },
    ];

    const windowStats = benchmark(200, () => {
      const win = computeVirtualWindow({
        totalCount: ROW_COUNT,
        rowHeight: 26,
        scrollTop: 1_250_000,
        viewportHeight: 520,
        overscan: 6,
      });
      expect(win.visibleCount).toBeLessThanOrEqual(40);
    });

    let lastHtml = "";
    const renderStats = benchmark(25, () => {
      lastHtml = renderToStaticMarkup(
        React.createElement(VirtualTable<SyntheticGeneRow>, {
          rows,
          columns,
          getRowKey: (r) => r.id,
          rowHeight: 26,
          height: 390,
          showFilter: true,
          ariaLabel: "Synthetic 100k row benchmark table",
        }),
      );
    });

    // Ensure O(1) DOM rendering (only visible viewport + overscan rows, NOT 100,000 rows)
    const renderedRows = (lastHtml.match(/role="row"/g) ?? []).length;
    expect(renderedRows).toBeGreaterThan(5);
    expect(renderedRows).toBeLessThan(60);

    console.info(
      JSON.stringify({
        benchmark: "VirtualTable_100k_rows",
        fixture: "SYNTHETIC_STRESS_FIXTURE",
        rows: ROW_COUNT,
        rendered_dom_rows: renderedRows,
        window_calc: windowStats,
        ssr_render: renderStats,
      }),
    );

    // O(1) window calculation must stay well under a single 60 Hz frame (16.6 ms)
    expect(windowStats.p95_ms).toBeLessThan(1.0);
    expect(renderStats.p95_ms).toBeLessThan(100);
  });

  it("benchmarks VirtualLogStream across 12,000 synthetic lines (bounded to 10,000 cap)", () => {
    const LINE_COUNT = 12_000;
    const lines: LogLineEntry[] = new Array<LogLineEntry>(LINE_COUNT);
    for (let i = 0; i < LINE_COUNT; i += 1) {
      lines[i] = {
        seq: i + 1,
        timestamp: "07:40:00",
        stream: i % 10 === 0 ? "stderr" : "stdout",
        text: `[SYNTHETIC_LOG] worker phase=stage1 step=${i} rss_mb=412`,
      };
    }

    let lastHtml = "";
    const stats = benchmark(25, () => {
      lastHtml = renderToStaticMarkup(
        React.createElement(VirtualLogStream, {
          lines,
          maxBufferedLines: 10_000,
          height: 240,
          lineHeight: 20,
        }),
      );
    });

    expect(lastHtml).toContain("10,000");

    console.info(
      JSON.stringify({
        benchmark: "VirtualLogStream_12k_capped_10k",
        fixture: "SYNTHETIC_STRESS_FIXTURE",
        input_lines: LINE_COUNT,
        cap: 10_000,
        ssr_render: stats,
      }),
    );

    expect(stats.p95_ms).toBeLessThan(80);
  });

  it("benchmarks ScatterPlot LTTB decimation & render across 50,000 synthetic points", () => {
    const POINT_COUNT = 50_000;
    const TARGET_MAX = 1_500;
    const points: ScatterPoint[] = new Array<ScatterPoint>(POINT_COUNT);
    for (let i = 0; i < POINT_COUNT; i += 1) {
      const x = (i / POINT_COUNT) * 10 - 5;
      points[i] = {
        id: `pt_${i}`,
        label: `SYN_GENE_${i}`,
        x,
        y: Math.sin(x * 3) * 2 + ((i % 13) - 6) * 0.1,
      };
    }

    let decimatedCount = 0;
    const lttbStats = benchmark(25, () => {
      const res = decimateSeriesLttb(points, TARGET_MAX);
      expect(res.downsampled).toBe(true);
      expect(res.originalCount).toBe(POINT_COUNT);
      decimatedCount = res.points.length;
    });

    let lastHtml = "";
    const renderStats = benchmark(15, () => {
      lastHtml = renderToStaticMarkup(
        React.createElement(ScatterPlot, {
          title: "Synthetic 50k Stress Scatter",
          xLabel: "Observed delta",
          xUnit: "log2FC",
          yLabel: "Predicted delta",
          yUnit: "log2FC",
          maxPointsPerSeries: TARGET_MAX,
          series: [
            {
              id: "syn",
              label: "Synthetic Stress Series",
              origin: "synthetic",
              points,
            },
          ],
        }),
      );
    });

    expect(decimatedCount).toBe(TARGET_MAX);
    expect(lastHtml).toContain("LTTB");

    console.info(
      JSON.stringify({
        benchmark: "ScatterPlot_50k_LTTB_1500",
        fixture: "SYNTHETIC_STRESS_FIXTURE",
        input_points: POINT_COUNT,
        output_points: decimatedCount,
        lttb_decimate: lttbStats,
        ssr_render: renderStats,
      }),
    );

    expect(lttbStats.p95_ms).toBeLessThan(25);
    expect(renderStats.p95_ms).toBeLessThan(120);
  });
});
