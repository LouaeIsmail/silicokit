import { useMemo, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { Info } from "lucide-react";
import { ChartFrame } from "../charts/ChartFrame.js";

export interface ImportedStructureAtom {
  chain: string;
  residueIndex: number;
  residueName: string;
  x: number;
  y: number;
  z: number;
}

export interface SequenceViewerProps {
  title?: string;
  sequenceId: string;
  sequence: string;
  /** Optional per-residue embedding L2 norms (length matches sequence). */
  perResidueNorms?: readonly number[];
  /** Optional imported PDB/mmCIF C-alpha coordinates — NEVER synthesized from ESM-2 embeddings! */
  importedStructure?: {
    sourceFileName: string;
    format: "pdb" | "mmcif";
    caAtoms: readonly ImportedStructureAtom[];
  };
  onSelectResidue?: (position1Based: number, residue: string, norm?: number) => void;
  className?: string;
  style?: CSSProperties;
}

/**
 * Protein sequence & per-residue embedding norm viewer with mandatory ESM-2 non-structure disclaimer,
 * plus an optional orthographic C-alpha backbone canvas strictly for imported PDB/mmCIF files.
 */
export function SequenceViewer({
  title = "Protein Sequence & Residue Embedding Profile",
  sequenceId,
  sequence,
  perResidueNorms,
  importedStructure,
  onSelectResidue,
  className,
  style,
}: SequenceViewerProps) {
  const [selectedPos, setSelectedPos] = useState<number | null>(null);
  const [rotYDeg, setRotYDeg] = useState(25);
  const [rotXDeg, setRotXDeg] = useState(15);
  const structSvgRef = useRef<SVGSVGElement | null>(null);

  const cleanSeq = sequence.trim();
  const maxNorm = useMemo(() => {
    if (!perResidueNorms || perResidueNorms.length === 0) return 1;
    const finite = perResidueNorms.filter((n) => Number.isFinite(n));
    return Math.max(1e-6, ...finite);
  }, [perResidueNorms]);

  const missingNorms = useMemo(() => {
    if (!perResidueNorms) return 0;
    return perResidueNorms.filter((n) => !Number.isFinite(n)).length;
  }, [perResidueNorms]);

  // Project imported PDB/mmCIF C-alpha coordinates cleanly (only when real file supplied)
  const projectedBackbone = useMemo(() => {
    if (!importedStructure || importedStructure.caAtoms.length === 0) return null;
    const atoms = importedStructure.caAtoms;
    const cx = atoms.reduce((s, a) => s + a.x, 0) / atoms.length;
    const cy = atoms.reduce((s, a) => s + a.y, 0) / atoms.length;
    const cz = atoms.reduce((s, a) => s + a.z, 0) / atoms.length;

    const ry = (rotYDeg * Math.PI) / 180;
    const rx = (rotXDeg * Math.PI) / 180;
    const cosY = Math.cos(ry);
    const sinY = Math.sin(ry);
    const cosX = Math.cos(rx);
    const sinX = Math.sin(rx);

    const pts = atoms.map((a) => {
      const dx = a.x - cx;
      const dy = a.y - cy;
      const dz = a.z - cz;
      const x1 = dx * cosY + dz * sinY;
      const z1 = -dx * sinY + dz * cosY;
      const y2 = dy * cosX - z1 * sinX;
      const z2 = dy * sinX + z1 * cosX;
      return { ...a, px: x1, py: y2, pz: z2 };
    });

    const maxExtent = Math.max(
      1,
      ...pts.map((p) => Math.max(Math.abs(p.px), Math.abs(p.py))),
    );
    return { pts, maxExtent };
  }, [importedStructure, rotXDeg, rotYDeg]);

  const blocks = useMemo(() => {
    const out: { start: number; chunk: string }[] = [];
    for (let i = 0; i < cleanSeq.length; i += 10) {
      out.push({ start: i + 1, chunk: cleanSeq.slice(i, i + 10) });
    }
    return out;
  }, [cleanSeq]);

  return (
    <div
      className={className}
      style={{ display: "flex", flexDirection: "column", gap: "var(--sk-space-4)", ...style }}
    >
      <ChartFrame
        title={`${title} — ${sequenceId}`}
        subtitle={`${cleanSeq.length.toLocaleString("en-US")} residues${perResidueNorms ? " · per-residue L2 norm shown below sequence" : ""}`}
        units={perResidueNorms ? "L2 norm" : "IUPAC aa"}
        sampleCount={cleanSeq.length}
        missingCount={missingNorms}
        origins={perResidueNorms ? ["predicted"] : ["measured"]}
        footerNote={
          selectedPos != null
            ? (() => {
                const selectedNorm = perResidueNorms?.[selectedPos - 1];
                return `Selected residue ${selectedPos}: ${cleanSeq[selectedPos - 1] ?? ""}${selectedNorm != null ? ` · embedding L2 norm = ${selectedNorm.toFixed(4)}` : ""}`;
              })()
            : "Click any residue to inspect position and per-residue embedding norm."
        }
      >
        <div
          role="note"
          data-non-structure-disclaimer="true"
          style={{
            display: "flex",
            alignItems: "center",
            gap: "6px",
            padding: "6px 8px",
            marginBottom: "10px",
            borderRadius: "var(--sk-radius-sm)",
            border: "1px solid var(--sk-border-default)",
            backgroundColor: "var(--sk-bg-surface-subtle)",
            fontSize: "var(--sk-text-xs)",
            color: "var(--sk-text-secondary)",
          }}
        >
          <Info size={13} aria-hidden="true" style={{ color: "var(--sk-accent-text)", flexShrink: 0 }} />
          <span>
            ESM-2 embeddings are sequence representations, not 3D atomic protein structures. Import a PDB or mmCIF file to inspect 3D coordinates.
          </span>
        </div>

        <div
          style={{
            display: "flex",
            flexWrap: "wrap",
            gap: "12px",
            fontFamily: "var(--sk-font-mono)",
            fontSize: "var(--sk-text-xs)",
          }}
        >
          {blocks.map((block) => (
            <div key={block.start} style={{ display: "flex", flexDirection: "column", gap: "3px" }}>
              <span style={{ fontSize: "var(--sk-text-2xs)", color: "var(--sk-text-muted)" }}>
                {block.start}
              </span>
              <div style={{ display: "flex", gap: "1px" }}>
                {block.chunk.split("").map((aa, offset) => {
                  const pos = block.start + offset;
                  const norm = perResidueNorms?.[pos - 1];
                  const barH =
                    norm != null && Number.isFinite(norm)
                      ? Math.max(2, Math.round((norm / maxNorm) * 18))
                      : 0;
                  const isSel = selectedPos === pos;
                  return (
                    <button
                      key={pos}
                      type="button"
                      title={`Pos ${pos} (${aa})${norm != null ? ` · norm=${norm.toFixed(3)}` : ""}`}
                      onClick={() => {
                        setSelectedPos(pos);
                        onSelectResidue?.(pos, aa, norm);
                      }}
                      className="sk-focusable"
                      style={{
                        display: "flex",
                        flexDirection: "column",
                        alignItems: "center",
                        width: "16px",
                        padding: "2px 0",
                        border: isSel
                          ? "1px solid var(--sk-border-selected)"
                          : "1px solid transparent",
                        borderRadius: "2px",
                        backgroundColor: isSel ? "var(--sk-bg-selected)" : "transparent",
                        color: "var(--sk-text-primary)",
                        fontFamily: "var(--sk-font-mono)",
                        fontSize: "11px",
                        cursor: "pointer",
                      }}
                    >
                      <span>{aa}</span>
                      {perResidueNorms && (
                        <span
                          aria-hidden="true"
                          style={{
                            width: "8px",
                            height: `${barH}px`,
                            marginTop: "2px",
                            backgroundColor: "var(--sk-series-predicted)",
                            borderRadius: "1px",
                          }}
                        />
                      )}
                    </button>
                  );
                })}
              </div>
            </div>
          ))}
        </div>
      </ChartFrame>

      {importedStructure && projectedBackbone && (
        <ChartFrame
          title={`Imported Structure Cα Backbone — ${importedStructure.sourceFileName}`}
          subtitle={`Format: ${importedStructure.format.toUpperCase()} · Orthographic projection of imported coordinates`}
          source={importedStructure.sourceFileName}
          units="Å"
          sampleCount={importedStructure.caAtoms.length}
          origins={["measured"]}
          svgRef={structSvgRef}
          exportFileName={`structure-${importedStructure.sourceFileName}`}
        >
          <div style={{ display: "flex", alignItems: "center", gap: "16px", marginBottom: "8px", fontSize: "var(--sk-text-xs)" }}>
            <label style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
              Yaw ({rotYDeg}°)
              <input
                type="range"
                min={-180}
                max={180}
                value={rotYDeg}
                onChange={(e) => setRotYDeg(Number(e.target.value))}
              />
            </label>
            <label style={{ display: "inline-flex", alignItems: "center", gap: "6px" }}>
              Pitch ({rotXDeg}°)
              <input
                type="range"
                min={-90}
                max={90}
                value={rotXDeg}
                onChange={(e) => setRotXDeg(Number(e.target.value))}
              />
            </label>
          </div>
          <svg
            ref={structSvgRef}
            role="img"
            aria-label={`Imported structure ${importedStructure.sourceFileName}`}
            viewBox="0 0 420 240"
            width={420}
            height={240}
            style={{ display: "block", border: "1px solid var(--sk-border-subtle)", borderRadius: "var(--sk-radius-sm)" }}
          >
            <polyline
              fill="none"
              stroke="var(--sk-series-computed)"
              strokeWidth={1.8}
              points={projectedBackbone.pts
                .map((p) => {
                  const x = 210 + (p.px / projectedBackbone.maxExtent) * 165;
                  const y = 120 - (p.py / projectedBackbone.maxExtent) * 95;
                  return `${x.toFixed(1)},${y.toFixed(1)}`;
                })
                .join(" ")}
            />
            {projectedBackbone.pts.map((p, idx) => {
              const x = 210 + (p.px / projectedBackbone.maxExtent) * 165;
              const y = 120 - (p.py / projectedBackbone.maxExtent) * 95;
              return (
                <circle key={`${p.chain}-${p.residueIndex}-${idx}`} cx={x} cy={y} r={2.4} fill="var(--sk-accent-solid)">
                  <title>{`${p.chain}:${p.residueName}${p.residueIndex} (${p.x.toFixed(1)}, ${p.y.toFixed(1)}, ${p.z.toFixed(1)} Å)`}</title>
                </circle>
              );
            })}
          </svg>
        </ChartFrame>
      )}
    </div>
  );
}
