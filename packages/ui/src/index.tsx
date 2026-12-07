// Brand marks & horizontal lockups
export { SilicoKitMark, SilicoKitLockup } from "./brand/BrandMarks.js";
export type { BrandMarkVariant, SilicoKitMarkProps, SilicoKitLockupProps } from "./brand/BrandMarks.js";

// Utilities (decimal byte formatting, install labels, virtualization, keyboard focus, LTTB, SVG export)
export {
  formatDecimalBytes,
  formatExactBytes,
  formatInstallActionLabel,
  computeVirtualWindow,
  nextListFocusIndex,
  decimateSeriesLttb,
  exportSvgElement,
} from "./utils/formatters.js";
export type {
  InstallActionLabelInput,
  VirtualWindowInput,
  VirtualWindowResult,
  Point2D,
  DecimatedResult,
} from "./utils/formatters.js";

// Dense macOS IDE & virtualized primitives
export { StatusBadge } from "./components/StatusBadge.js";
export type { SilicoKitStatus, StatusBadgeProps } from "./components/StatusBadge.js";

export { DataOriginTag, SeriesShapeGlyph } from "./components/DataOriginTag.js";
export type { ScientificDataOrigin, DataOriginTagProps } from "./components/DataOriginTag.js";

export { EmptyState } from "./components/EmptyState.js";
export type { EmptyStateAction, EmptyStateProps } from "./components/EmptyState.js";

export { ErrorBanner } from "./components/ErrorBanner.js";
export type { ErrorBannerProps } from "./components/ErrorBanner.js";

export { ModalSheet } from "./components/ModalSheet.js";
export type { ModalSheetProps } from "./components/ModalSheet.js";

export { Toolbar } from "./components/Toolbar.js";
export type { ToolbarAction, ToolbarProps } from "./components/Toolbar.js";

export { SplitPane } from "./components/SplitPane.js";
export type { SplitPaneProps } from "./components/SplitPane.js";

export { TabBar } from "./components/TabBar.js";
export type { TabItem, TabBarProps } from "./components/TabBar.js";

export { TreeView } from "./components/TreeView.js";
export type { TreeNodeItem, TreeViewProps } from "./components/TreeView.js";

export { CommandPalette } from "./components/CommandPalette.js";
export type { CommandPaletteItem, CommandPaletteProps } from "./components/CommandPalette.js";

export { ShortcutsModal, DEFAULT_MACOS_SHORTCUT_GROUPS } from "./components/ShortcutsModal.js";
export type { ShortcutGroupEntry, ShortcutGroup, ShortcutsModalProps } from "./components/ShortcutsModal.js";

export { VirtualTable } from "./components/VirtualTable.js";
export type { VirtualColumn, VirtualTableProps } from "./components/VirtualTable.js";

export { VirtualLogStream } from "./components/VirtualLogStream.js";
export type { LogLineEntry, VirtualLogStreamProps } from "./components/VirtualLogStream.js";

// Three strictly separated pickers & inline install sheet
export type {
  ModelInstallState,
  ModelValidationStatus,
  ModelLicenseGate,
  ModelExecutionMode,
  ScientificModelItem,
  MemoryEstimate,
  ModelInstallPlan,
  InstallStage,
  InstallProgressState,
  ComputeTargetItem,
  AgentProviderItem,
  AgentModelItem,
} from "./pickers/types.js";

export { ScientificModelPicker } from "./pickers/ScientificModelPicker.js";
export type { ScientificModelPickerProps } from "./pickers/ScientificModelPicker.js";

export { ModelInstallSheet } from "./pickers/ModelInstallSheet.js";
export type { ModelInstallSheetProps } from "./pickers/ModelInstallSheet.js";

export { ComputeTargetPicker } from "./pickers/ComputeTargetPicker.js";
export type { ComputeTargetPickerProps } from "./pickers/ComputeTargetPicker.js";

export { AgentProviderPicker } from "./pickers/AgentProviderPicker.js";
export type { AgentProviderPickerProps } from "./pickers/AgentProviderPicker.js";

// Scientific charts
export { ChartFrame } from "./charts/ChartFrame.js";
export type { ChartLegendItem, ChartFrameProps } from "./charts/ChartFrame.js";

export { ScatterPlot } from "./charts/ScatterPlot.js";
export type { ScatterPoint, ScatterSeries, ScatterPlotProps } from "./charts/ScatterPlot.js";

export { ExpressionHeatmap } from "./charts/ExpressionHeatmap.js";
export type { ExpressionHeatmapProps } from "./charts/ExpressionHeatmap.js";

export { RankedTokenChart } from "./charts/RankedTokenChart.js";
export type { RankedTokenEntry, RankedTokenChartProps } from "./charts/RankedTokenChart.js";

export { DistributionPlot } from "./charts/DistributionPlot.js";
export type { DistributionSeries, DistributionPlotProps } from "./charts/DistributionPlot.js";

// Domain widgets
export { SequenceViewer } from "./domain/SequenceViewer.js";
export type { ImportedStructureAtom, SequenceViewerProps } from "./domain/SequenceViewer.js";

export { DagGraphCanvas } from "./domain/DagGraphCanvas.js";
export type {
  DagNodeKind,
  DagNodeState,
  DagPortSpec,
  DagNodeSpec,
  DagEdgeSpec,
  DagGraphCanvasProps,
} from "./domain/DagGraphCanvas.js";

export { AssertionBuilder, serializeAssertionToYaml } from "./domain/AssertionBuilder.js";
export type { AssertionOperator, AssertionDraft, AssertionBuilderProps } from "./domain/AssertionBuilder.js";

export { ApprovalCard } from "./domain/ApprovalCard.js";
export type {
  ApprovalRiskLevel,
  ApprovalEgressPreview,
  ApprovalCardProps,
} from "./domain/ApprovalCard.js";
