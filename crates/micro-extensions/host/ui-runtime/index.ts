// `@micro/ui`: the catalog components, the hooks and the JSX element helpers.

import { createElement, type UiElement } from "./jsx-runtime.ts";

export * from "./hooks.ts";
export { createElement, Fragment, isElement, jsx, jsxs, type UiElement } from "./jsx-runtime.ts";
export { KINDS, SPACES, TEXT_SIZES, TONES } from "./catalog.ts";
export type { IconName, Kind, Space, TextSize, Tone } from "./catalog.ts";

export type Node = UiElement | string | number | boolean | null | undefined | Node[];
export type Modifiers = { shift: boolean; secondary: boolean; alt: boolean };
export type Props = Record<string, any> & { children?: Node };
export type ComponentType<P = any> = (props: P) => unknown;

function catalog(kind: string): (props: Props) => UiElement {
	const component = (props: Props) => createElement(kind, props);
	Object.defineProperty(component, "name", { value: kind });
	return component;
}

// Layout
export const Page = catalog("Page");
export const PageHeader = catalog("PageHeader");
export const Surface = catalog("Surface");
export const Row = catalog("Row");
export const Column = catalog("Column");
export const Split = catalog("Split");
export const Section = catalog("Section");
export const Tabs = catalog("Tabs");
export const Scroll = catalog("Scroll");
export const Card = catalog("Card");
export const Divider = catalog("Divider");
export const Spacer = catalog("Spacer");
// Lists
export const VirtualList = catalog("VirtualList");
export const GroupedList = catalog("GroupedList");
export const ListGroup = catalog("ListGroup");
export const ListRow = catalog("ListRow");
export const DetailRow = catalog("DetailRow");
export const MetaList = catalog("MetaList");
export const MetaRow = catalog("MetaRow");
export const Table = catalog("Table");
// Content
export const Text = catalog("Text");
export const Badge = catalog("Badge");
export const Icon = catalog("Icon");
export const Avatar = catalog("Avatar");
export const Markdown = catalog("Markdown");
export const CodeBlock = catalog("CodeBlock");
export const DiffSnippet = catalog("DiffSnippet");
// Controls
export const Button = catalog("Button");
export const IconButton = catalog("IconButton");
export const SearchInput = catalog("SearchInput");
export const TextInput = catalog("TextInput");
export const MarkdownComposer = catalog("MarkdownComposer");
export const FilterMenu = catalog("FilterMenu");
export const CandidatePicker = catalog("CandidatePicker");
export const Select = catalog("Select");
export const Switch = catalog("Switch");
export const Menu = catalog("Menu");
export const MenuItem = catalog("MenuItem");
// Feedback
export const EmptyState = catalog("EmptyState");
export const Alert = catalog("Alert");
export const Skeleton = catalog("Skeleton");
export const Spinner = catalog("Spinner");
