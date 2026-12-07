/**
 * Formatting, virtualization, keyboard navigation, and scientific decimation utilities.
 * All byte formatting strictly uses decimal SI units (1 GB = 1_000_000_000 B) per ARCHITECTURE.md.
 */

export function formatDecimalBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) {
    return "Unknown";
  }
  if (bytes === 0) return "0 B";
  if (bytes < 1_000) return `${Math.round(bytes)} B`;
  if (bytes < 1_000_000) return `${(bytes / 1_000).toFixed(1)} KB`;
  if (bytes < 1_000_000_000) return `${(bytes / 1_000_000).toFixed(1)} MB`;
  return `${(bytes / 1_000_000_000).toFixed(1)} GB`;
}

export function formatExactBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) {
    return "Unresolved byte count";
  }
  return `${Math.round(bytes).toLocaleString("en-US")} bytes`;
}

export interface InstallActionLabelInput {
  displayName: string;
  executionMode: "local_weights" | "hosted_api" | "remote_worker";
  installState:
    | "not_installed"
    | "downloading"
    | "verifying"
    | "installing_env"
    | "smoke_testing"
    | "ready"
    | "partial"
    | "corrupted"
    | "failed";
  /** Net bytes remaining to download (already cached bytes excluded). Null/undefined if unresolved. */
  remainingDownloadBytes?: number | null;
  /** Bytes already cached locally. */
  cachedBytes?: number | null;
  /** Connected state for API-only models. */
  apiConnected?: boolean;
}

/**
 * Formats exact model picker / install action label per DESIGN_SYSTEM.md & ARCHITECTURE.md:
 * - API-only: "Connect" (or "Use" when connected) — NEVER invents a GB size.
 * - Ready local model: "Use"
 * - Partial install: "Resume · X.X GB remaining" (or "Resume install" if unresolved)
 * - Uninstalled with resolved download size: "Install <Name> · X.X GB" (or "0 B (cached)")
 * - Uninstalled with unknown/unresolved size: "Calculate download size"
 */
export function formatInstallActionLabel(input: InstallActionLabelInput): string {
  if (input.executionMode === "hosted_api") {
    return input.apiConnected ? "Use" : "Connect";
  }

  if (input.installState === "ready") {
    return "Use";
  }

  if (
    input.installState === "downloading" ||
    input.installState === "verifying" ||
    input.installState === "installing_env" ||
    input.installState === "smoke_testing"
  ) {
    return "Installing…";
  }

  if (input.installState === "corrupted") {
    return "Repair install";
  }

  if (input.installState === "partial") {
    if (input.remainingDownloadBytes != null && input.remainingDownloadBytes > 0) {
      return `Resume · ${formatDecimalBytes(input.remainingDownloadBytes)} remaining`;
    }
    return "Resume install";
  }

  // not_installed or failed
  if (input.remainingDownloadBytes == null) {
    return "Calculate download size";
  }

  if (input.remainingDownloadBytes === 0 && (input.cachedBytes ?? 0) > 0) {
    return `Install ${input.displayName} · 0 B (cached)`;
  }

  return `Install ${input.displayName} · ${formatDecimalBytes(input.remainingDownloadBytes)}`;
}

export interface VirtualWindowInput {
  totalCount: number;
  rowHeight: number;
  scrollTop: number;
  viewportHeight: number;
  overscan?: number;
}

export interface VirtualWindowResult {
  startIndex: number;
  endIndex: number;
  offsetY: number;
  totalHeight: number;
  visibleCount: number;
}

/**
 * Pure O(1) virtualized window calculation for 100k+ row tables and 10k+ line log streams.
 */
export function computeVirtualWindow({
  totalCount,
  rowHeight,
  scrollTop,
  viewportHeight,
  overscan = 6,
}: VirtualWindowInput): VirtualWindowResult {
  const safeTotal = Math.max(0, Math.floor(totalCount));
  const safeRowH = Math.max(1, rowHeight);
  const safeScroll = Math.max(0, scrollTop);
  const safeViewport = Math.max(safeRowH, viewportHeight);

  if (safeTotal === 0) {
    return { startIndex: 0, endIndex: 0, offsetY: 0, totalHeight: 0, visibleCount: 0 };
  }

  const rawStart = Math.floor(safeScroll / safeRowH);
  const rawEnd = Math.ceil((safeScroll + safeViewport) / safeRowH);
  const startIndex = Math.max(0, rawStart - overscan);
  const endIndex = Math.min(safeTotal, rawEnd + overscan);

  return {
    startIndex,
    endIndex,
    offsetY: startIndex * safeRowH,
    totalHeight: safeTotal * safeRowH,
    visibleCount: Math.max(0, endIndex - startIndex),
  };
}

/**
 * Keyboard roving-focus index calculator for lists, trees, tabs, and command palettes.
 */
export function nextListFocusIndex(
  currentIndex: number,
  key: string,
  totalLength: number,
  pageSize = 10,
): number {
  if (totalLength <= 0) return -1;
  const clamped = Math.min(Math.max(currentIndex, 0), totalLength - 1);
  switch (key) {
    case "ArrowDown":
    case "ArrowRight":
      return (clamped + 1) % totalLength;
    case "ArrowUp":
    case "ArrowLeft":
      return (clamped - 1 + totalLength) % totalLength;
    case "Home":
      return 0;
    case "End":
      return totalLength - 1;
    case "PageDown":
      return Math.min(totalLength - 1, clamped + pageSize);
    case "PageUp":
      return Math.max(0, clamped - pageSize);
    default:
      return clamped;
  }
}

export interface Point2D {
  x: number;
  y: number;
}

export interface DecimatedResult<T extends Point2D> {
  points: T[];
  downsampled: boolean;
  originalCount: number;
  method?: string;
}

/**
 * Largest-Triangle-Three-Buckets (LTTB) downsampler for large scientific point clouds.
 * Preserves endpoints and local extrema while honestly reporting downsampling metadata.
 */
export function decimateSeriesLttb<T extends Point2D>(
  data: readonly T[],
  maxPoints: number,
): DecimatedResult<T> {
  const n = data.length;
  if (maxPoints < 3 || n <= maxPoints) {
    return { points: [...data], downsampled: false, originalCount: n };
  }

  const first = data[0];
  const last = data[n - 1];
  if (!first || !last) {
    return { points: [...data], downsampled: false, originalCount: n };
  }

  const sampled: T[] = [first];
  const bucketSize = (n - 2) / (maxPoints - 2);
  let a = 0;

  for (let i = 0; i < maxPoints - 2; i++) {
    const avgRangeStart = Math.floor((i + 1) * bucketSize) + 1;
    const avgRangeEnd = Math.min(Math.floor((i + 2) * bucketSize) + 1, n);
    let avgX = 0;
    let avgY = 0;
    const avgLen = Math.max(1, avgRangeEnd - avgRangeStart);
    for (let j = avgRangeStart; j < avgRangeEnd; j++) {
      const pt = data[j];
      if (pt) {
        avgX += pt.x;
        avgY += pt.y;
      }
    }
    avgX /= avgLen;
    avgY /= avgLen;

    const rangeOffs = Math.floor(i * bucketSize) + 1;
    const rangeTo = Math.min(Math.floor((i + 1) * bucketSize) + 1, n - 1);

    const pointA = data[a];
    const pointAx = pointA?.x ?? 0;
    const pointAy = pointA?.y ?? 0;
    let maxArea = -1;
    let nextA = rangeOffs;

    for (let j = rangeOffs; j < rangeTo; j++) {
      const pt = data[j];
      if (!pt) continue;
      const area = Math.abs(
        (pointAx - avgX) * (pt.y - pointAy) - (pointAx - pt.x) * (avgY - pointAy),
      );
      if (area > maxArea) {
        maxArea = area;
        nextA = j;
      }
    }

    const chosen = data[nextA];
    if (chosen) sampled.push(chosen);
    a = nextA;
  }

  sampled.push(last);
  return {
    points: sampled,
    downsampled: true,
    originalCount: n,
    method: `LTTB (${sampled.length.toLocaleString("en-US")} of ${n.toLocaleString("en-US")} pts)`,
  };
}

/**
 * Browser SVG/PNG export helper for scientific plots.
 * Safely serializes an SVGElement to downloadable SVG or 2x high-DPI PNG.
 */
export function exportSvgElement(
  svgEl: SVGSVGElement | null,
  filenameBase: string,
  format: "svg" | "png",
): void {
  if (!svgEl || typeof document === "undefined" || typeof XMLSerializer === "undefined") {
    return;
  }
  const serializer = new XMLSerializer();
  const source = serializer.serializeToString(svgEl);
  const svgBlob = new Blob([source], { type: "image/svg+xml;charset=utf-8" });
  const url = URL.createObjectURL(svgBlob);

  if (format === "svg") {
    const link = document.createElement("a");
    link.href = url;
    link.download = `${filenameBase}.svg`;
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    return;
  }

  const img = new Image();
  img.onload = () => {
    const rect = svgEl.getBoundingClientRect();
    const scale = 2;
    const w = Math.max(1, Math.round((rect.width || 640) * scale));
    const h = Math.max(1, Math.round((rect.height || 360) * scale));
    const canvas = document.createElement("canvas");
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext("2d");
    if (ctx) {
      ctx.scale(scale, scale);
      ctx.drawImage(img, 0, 0, w / scale, h / scale);
      const pngUrl = canvas.toDataURL("image/png");
      const link = document.createElement("a");
      link.href = pngUrl;
      link.download = `${filenameBase}.png`;
      link.click();
    }
    URL.revokeObjectURL(url);
  };
  img.src = url;
}
