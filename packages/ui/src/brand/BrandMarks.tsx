import { useId } from "react";
import type { CSSProperties } from "react";

// Exact geometric folded-ribbon S/K paths synchronized with assets/brand/silicokit-mark*.svg
const S_HANG_PATH = "M 108.00 72.30 L 143.00 93.30 L 143.00 94.50 Q 143.00 95.30 142.34 95.74 L 108.00 118.80 Z";
const S_MID_PATH = "M 21.00 118.80 L 55.50 98.80 L 106.00 130.80 L 106.00 133.30 L 72.50 153.30 L 21.00 120.50 Z";
const S_TOP_PATH = "M 21.00 87.50 L 21.00 80.50 L 27.00 76.90 L 97.43 34.64 Q 103.00 31.30 108.57 34.64 L 137.43 51.96 Q 143.00 55.30 143.00 61.80 L 143.00 92.30 Q 143.00 95.30 140.43 93.76 L 107.29 73.87 Q 103.00 71.30 98.71 73.87 L 21.86 119.99 Q 21.00 120.50 21.00 119.50 Z";
const S_BOT_PATH = "M 17.00 191.20 L 17.00 184.70 L 22.57 181.36 L 103.00 133.10 Q 106.00 131.30 106.00 134.80 L 106.00 164.80 Q 106.00 171.30 100.43 174.64 L 17.69 224.29 Q 17.00 224.70 17.00 223.90 Z";
const K_STEM_PATH = "M 115.00 173.30 L 148.00 146.30 L 148.00 197.50 Q 148.00 199.50 146.29 200.53 L 115.69 218.89 Q 115.00 219.30 115.00 218.50 Z";
const K_LEG_PATH = "M 145.00 149.50 L 170.00 130.50 L 238.29 198.79 Q 239.00 199.50 238.00 199.50 L 197.50 199.50 Q 195.00 199.50 193.23 197.73 Z";
const K_ARM_PATH = "M 115.00 145.80 L 115.00 139.30 L 119.95 135.09 L 193.09 72.92 Q 195.00 71.30 197.50 71.30 L 238.50 71.30 Q 239.00 71.30 238.62 71.62 L 115.76 176.05 Q 115.00 176.70 115.00 175.70 Z";

export type BrandMarkVariant = "light" | "dark" | "mono";

export interface SilicoKitMarkProps {
  variant?: BrandMarkVariant;
  size?: number;
  className?: string;
  style?: CSSProperties;
  "aria-label"?: string;
}

function MarkPaths({ variant, prefix }: { variant: BrandMarkVariant; prefix: string }) {
  if (variant === "mono") {
    return (
      <g>
        <path d={S_HANG_PATH} fill="currentColor" opacity="0.58" />
        <path d={S_MID_PATH} fill="currentColor" opacity="0.72" />
        <path d={S_TOP_PATH} fill="currentColor" />
        <path d={S_BOT_PATH} fill="currentColor" />
        <path d={K_STEM_PATH} fill="currentColor" opacity="0.64" />
        <path d={K_LEG_PATH} fill="currentColor" opacity="0.76" />
        <path d={K_ARM_PATH} fill="currentColor" />
      </g>
    );
  }

  return (
    <g>
      <path d={S_HANG_PATH} fill={`url(#${prefix}s-hang)`} />
      <path d={S_MID_PATH} fill={`url(#${prefix}s-mid)`} />
      <path d={S_TOP_PATH} fill={`url(#${prefix}s-top)`} />
      <path d={S_BOT_PATH} fill={`url(#${prefix}s-bot)`} />
      <path d={K_STEM_PATH} fill={`url(#${prefix}k-stem)`} />
      <path d={K_LEG_PATH} fill={`url(#${prefix}k-leg)`} />
      <path d={K_ARM_PATH} fill={`url(#${prefix}k-arm)`} />
    </g>
  );
}

function MarkDefs({ variant, prefix }: { variant: Exclude<BrandMarkVariant, "mono">; prefix: string }) {
  if (variant === "dark") {
    return (
      <defs>
        <linearGradient id={`${prefix}s-top`} x1="20" y1="80" x2="144" y2="62" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#6FE5C5" />
          <stop offset="52%" stopColor="#48C9A9" />
          <stop offset="100%" stopColor="#2FA08A" />
        </linearGradient>
        <linearGradient id={`${prefix}s-hang`} x1="126" y1="74" x2="116" y2="116" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#125247" />
          <stop offset="34%" stopColor="#39B094" />
          <stop offset="100%" stopColor="#7AE8C9" />
        </linearGradient>
        <linearGradient id={`${prefix}s-mid`} x1="36" y1="106" x2="90" y2="144" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#58CAAE" />
          <stop offset="18%" stopColor="#9EF3DC" />
          <stop offset="50%" stopColor="#B9F9E7" />
          <stop offset="82%" stopColor="#8AEBCE" />
          <stop offset="100%" stopColor="#4DBFA3" />
        </linearGradient>
        <linearGradient id={`${prefix}s-bot`} x1="18" y1="224" x2="106" y2="148" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#289A84" />
          <stop offset="52%" stopColor="#45C4A5" />
          <stop offset="100%" stopColor="#5BD9B8" />
        </linearGradient>
        <linearGradient id={`${prefix}k-arm`} x1="115" y1="170" x2="238" y2="70" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#EEF1F4" />
          <stop offset="46%" stopColor="#FAFBFD" />
          <stop offset="100%" stopColor="#E5E9EE" />
        </linearGradient>
        <linearGradient id={`${prefix}k-stem`} x1="126" y1="158" x2="138" y2="218" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#7C858F" />
          <stop offset="28%" stopColor="#CFD5DC" />
          <stop offset="100%" stopColor="#EAECEF" />
        </linearGradient>
        <linearGradient id={`${prefix}k-leg`} x1="158" y1="138" x2="224" y2="200" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#7A838D" />
          <stop offset="20%" stopColor="#D4DAE0" />
          <stop offset="68%" stopColor="#E8ECEF" />
          <stop offset="100%" stopColor="#EFF2F5" />
        </linearGradient>
      </defs>
    );
  }

  return (
    <defs>
      <linearGradient id={`${prefix}s-top`} x1="20" y1="80" x2="144" y2="62" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#288B7C" />
        <stop offset="52%" stopColor="#2F9484" />
        <stop offset="100%" stopColor="#1E7A6C" />
      </linearGradient>
      <linearGradient id={`${prefix}s-hang`} x1="126" y1="74" x2="116" y2="116" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#0E443C" />
        <stop offset="35%" stopColor="#1B6B5F" />
        <stop offset="100%" stopColor="#2B8E7F" />
      </linearGradient>
      <linearGradient id={`${prefix}s-mid`} x1="36" y1="106" x2="90" y2="144" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#247F70" />
        <stop offset="16%" stopColor="#4EC1AB" />
        <stop offset="50%" stopColor="#62CDB8" />
        <stop offset="84%" stopColor="#46B8A3" />
        <stop offset="100%" stopColor="#1D7163" />
      </linearGradient>
      <linearGradient id={`${prefix}s-bot`} x1="18" y1="224" x2="106" y2="148" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#1C7769" />
        <stop offset="52%" stopColor="#2F9484" />
        <stop offset="100%" stopColor="#238374" />
      </linearGradient>
      <linearGradient id={`${prefix}k-arm`} x1="115" y1="170" x2="238" y2="70" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#2B3138" />
        <stop offset="50%" stopColor="#1F2328" />
        <stop offset="100%" stopColor="#191D22" />
      </linearGradient>
      <linearGradient id={`${prefix}k-stem`} x1="126" y1="158" x2="138" y2="218" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#0D1013" />
        <stop offset="30%" stopColor="#1A1F24" />
        <stop offset="100%" stopColor="#293038" />
      </linearGradient>
      <linearGradient id={`${prefix}k-leg`} x1="158" y1="138" x2="224" y2="200" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#14181C" />
        <stop offset="22%" stopColor="#3C444D" />
        <stop offset="68%" stopColor="#4C555F" />
        <stop offset="100%" stopColor="#3E464F" />
      </linearGradient>
    </defs>
  );
}

/**
 * Original angular folded-ribbon S/K SilicoKit monogram.
 * Supports light, dark, and monochrome (`currentColor`) variations with unique gradient IDs.
 */
export function SilicoKitMark({
  variant = "light",
  size = 24,
  className,
  style,
  "aria-label": ariaLabel = "SilicoKit",
}: SilicoKitMarkProps) {
  const uid = useId().replace(/:/g, "");
  const prefix = `skm-${uid}-`;
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 256 256"
      width={size}
      height={size}
      fill="none"
      role="img"
      aria-label={ariaLabel}
      className={className}
      style={{ display: "inline-block", flexShrink: 0, ...style }}
    >
      {variant !== "mono" && <MarkDefs variant={variant} prefix={prefix} />}
      <MarkPaths variant={variant} prefix={prefix} />
    </svg>
  );
}

export interface SilicoKitLockupProps {
  variant?: "light" | "dark";
  height?: number;
  className?: string;
  style?: CSSProperties;
  "aria-label"?: string;
}

/**
 * Compact horizontal SilicoKit lockup (folded S/K mark + Inter wordmark).
 */
export function SilicoKitLockup({
  variant = "light",
  height = 28,
  className,
  style,
  "aria-label": ariaLabel = "SilicoKit",
}: SilicoKitLockupProps) {
  const uid = useId().replace(/:/g, "");
  const prefix = `skl-${uid}-`;
  const width = Math.round((height * 344) / 96);
  const textFill = variant === "dark" ? "#F0F2F5" : "#1F2328";

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 344 96"
      width={width}
      height={height}
      fill="none"
      role="img"
      aria-label={ariaLabel}
      className={className}
      style={{ display: "inline-block", flexShrink: 0, ...style }}
    >
      <MarkDefs variant={variant} prefix={prefix} />
      <g transform="translate(8, 8) scale(0.3125)">
        <MarkPaths variant={variant} prefix={prefix} />
      </g>
      <text
        x="98"
        y="64"
        fill={textFill}
        fontFamily="Inter, -apple-system, BlinkMacSystemFont, 'SF Pro Display', 'Helvetica Neue', sans-serif"
        fontSize="50"
        fontWeight="bold"
        letterSpacing="-0.03em"
      >
        SilicoKit
      </text>
    </svg>
  );
}
