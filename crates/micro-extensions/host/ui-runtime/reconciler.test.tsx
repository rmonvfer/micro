/** @jsxRuntime automatic @jsxImportSource @micro/ui */
import { beforeEach, describe, expect, test } from "bun:test";
import { createElement } from "./jsx-runtime.ts";
import { jsx } from "./jsx-runtime.ts";
import { Button, Column, ListRow, Page, Row, Text, useAsync, useCallback, useContext, createContext, useEffect, useMemo, useReducer, useRef, useState } from "./index.ts";
import { UiInstance } from "./reconciler.ts";
import { resetContext, setContext } from "./state.ts";
import { useAuth, useThreads } from "./hooks.ts";

function harness() {
	const sent: Record<string, any>[] = [];
	const instance = new UiInstance("test:1", { auth: { promptSignIn: async (p: string) => p === "github" } }, (m) => sent.push(m));
	const patches = () => sent.filter((m) => m.type === "gui_patch");
	const errors = () => sent.filter((m) => m.type === "gui_error");
	return { sent, instance, patches, errors };
}
const tick = () => new Promise((resolve) => setTimeout(resolve, 5));

beforeEach(() => resetContext());

describe("reconciler", () => {
	test("initial render emits creates, set_children and root", () => {
		const { instance, patches } = harness();
		instance.mount(
			<Column gap={2}>
				<Text>hello {"world"}</Text>
				<Text tone="muted">x</Text>
			</Column>,
		);
		expect(patches()).toHaveLength(1);
		expect(patches()[0]).toMatchObject({ seq: 1, instance_id: "test:1" });
		expect(patches()[0].ops).toEqual([
			{ op: "create", id: 2, kind: "Text", props: { text: "hello world" } },
			{ op: "create", id: 3, kind: "Text", props: { tone: "muted", text: "x" } },
			{ op: "create", id: 1, kind: "Column", props: { gap: 2 } },
			{ op: "set_children", id: 1, children: [2, 3] },
			{ op: "root", id: 1 },
		]);
	});

	test("a state change sends only the changed prop, once per microtask", async () => {
		const { instance, patches } = harness();
		let bump: () => void = () => {};
		function Counter() {
			const [n, setN] = useState(0);
			bump = () => setN((v) => v + 1);
			return <Text>{`count ${n}`}</Text>;
		}
		instance.mount(<Counter />);
		bump();
		bump();
		bump();
		await tick();
		expect(patches()).toHaveLength(2);
		expect(patches()[1].seq).toBe(2);
		expect(patches()[1].ops).toEqual([{ op: "set_props", id: 1, props: { text: "count 3" } }]);
	});

	test("callbacks become $cb with stable ids and events invoke the latest closure", async () => {
		const { instance, patches } = harness();
		const seen: unknown[] = [];
		let setLabel: (s: string) => void = () => {};
		function View() {
			const [label, set] = useState("a");
			setLabel = set;
			return <Button label={label} onClick={(mods: unknown) => seen.push([label, mods])} />;
		}
		instance.mount(<View />);
		const create = patches()[0].ops[0];
		expect(create.props.onClick).toEqual({ $cb: 1 });
		setLabel("b");
		await tick();
		expect(patches()[1].ops).toEqual([{ op: "set_props", id: 1, props: { label: "b" } }]);
		instance.dispatch(1, [{ shift: false }]);
		expect(seen).toEqual([["b", { shift: false }]]);
	});

	test("keyed children keep their nodes when reordered", async () => {
		const { instance, patches } = harness();
		let setItems: (v: string[]) => void = () => {};
		function List() {
			const [items, set] = useState(["a", "b", "c"]);
			setItems = set;
			return <Column>{items.map((i) => <ListRow key={i} id={i} title={i} />)}</Column>;
		}
		instance.mount(<List />);
		expect(patches()[0].ops.find((o) => o.op === "set_children")).toEqual({ op: "set_children", id: 1, children: [2, 3, 4] });
		setItems(["c", "a", "b"]);
		await tick();
		expect(patches()[1].ops).toEqual([{ op: "set_children", id: 1, children: [4, 2, 3] }]);
	});

	test("removal emits set_children then remove", async () => {
		const { instance, patches } = harness();
		let setItems: (v: string[]) => void = () => {};
		function List() {
			const [items, set] = useState(["a", "b"]);
			setItems = set;
			return <Column>{items.map((i) => <ListRow key={i} id={i} title={i} />)}</Column>;
		}
		instance.mount(<List />);
		setItems(["b"]);
		await tick();
		expect(patches()[1].ops).toEqual([
			{ op: "set_children", id: 1, children: [3] },
			{ op: "remove", id: 2 },
		]);
	});

	test("element props become $node slots", async () => {
		const { instance, patches } = harness();
		instance.mount(<Page header={<Text>head</Text>}><Text>body</Text></Page>);
		const ops = patches()[0].ops;
		expect(ops[0]).toEqual({ op: "create", id: 2, kind: "Text", props: { text: "head" } });
		expect(ops.find((o) => o.op === "create" && o.kind === "Page")).toMatchObject({ props: { header: { $node: 2 } } });
		expect(ops.find((o) => o.op === "set_children")).toEqual({ op: "set_children", id: 1, children: [3] });
	});

	test("a component inside a slot that re-renders updates the slot reference", async () => {
		const { instance, patches } = harness();
		let flip: () => void = () => {};
		function Head() {
			const [wide, set] = useState(false);
			flip = () => set(true);
			return wide ? <Row><Text>w</Text></Row> : <Text>n</Text>;
		}
		instance.mount(<Page header={<Head />}>x</Page>);
		flip();
		await tick();
		const ops = patches()[1].ops;
		expect(ops.some((o) => o.op === "set_props" && (o as any).props.header)).toBe(true);
		expect(ops.some((o) => o.op === "remove")).toBe(true);
	});

	test("unknown kind is reported, not thrown", () => {
		const { instance, errors, patches } = harness();
		instance.mount(<Column><Text>ok</Text>{jsx("div", { children: "no" })}</Column>);
		expect(errors()).toHaveLength(1);
		expect(errors()[0].message).toContain('unknown component kind "div"');
		expect(patches()[0].ops.find((o) => o.op === "set_children")).toEqual({ op: "set_children", id: 1, children: [2] });
	});

	test("bad tokens and non-serializable props are rejected with gui_error", () => {
		const { instance, errors, patches } = harness();
		class Thing {}
		instance.mount(<Text tone="purple" size="huge" data={new Thing()}>x</Text>);
		expect(errors().length).toBe(3);
		expect(patches()[0].ops[0]).toEqual({ op: "create", id: 1, kind: "Text", props: { text: "x" } });
	});

	test("render exceptions and handler exceptions send gui_error", async () => {
		const { instance, errors } = harness();
		function Boom(): never {
			throw new Error("nope");
		}
		instance.mount(<Column><Boom /><Button label="b" onClick={() => { throw new Error("click"); }} /></Column>);
		expect(errors()[0].message).toContain("nope");
		instance.dispatch(1, []);
		expect(errors()[1].message).toContain("click");
		const { instance: other, errors: otherErrors } = harness();
		other.mount(<Button label="b" onClick={async () => { throw new Error("later"); }} />);
		other.dispatch(1, []);
		await tick();
		expect(otherErrors()[0].message).toContain("later");
	});

	test("unmount removes callbacks and runs effect cleanups", () => {
		const { instance } = harness();
		const log: string[] = [];
		function View() {
			useEffect(() => {
				log.push("up");
				return () => log.push("down");
			}, []);
			return <Button label="b" onClick={() => log.push("click")} />;
		}
		instance.mount(<View />);
		expect(log).toEqual(["up"]);
		instance.unmount();
		expect(log).toEqual(["up", "down"]);
		instance.dispatch(1, []);
		expect(log).toEqual(["up", "down"]);
	});

	test("title comes from Surface", () => {
		const { instance, sent } = harness();
		instance.mount(<Page header={<Text>x</Text>}>y</Page>);
		expect(sent.some((m) => m.type === "gui_title")).toBe(false);
		const other = harness();
		other.instance.mount(createElement("Surface", { title: "Issues", badge: 3 }));
		expect(other.sent.find((m) => m.type === "gui_title")).toEqual({ type: "gui_title", instance_id: "test:1", title: "Issues", badge: "3" });
	});

	test("update with new props re-renders the root", () => {
		const { instance, patches } = harness();
		const View = (p: { n: number }) => <Text>{`n=${p.n}`}</Text>;
		instance.mount(<View n={1} />);
		instance.update(<View n={2} />);
		expect(patches()[1].ops).toEqual([{ op: "set_props", id: 1, props: { text: "n=2" } }]);
	});
});

describe("hooks", () => {
	test("effect cleanup runs before the next effect and respects deps", async () => {
		const { instance } = harness();
		const log: string[] = [];
		let set: (n: number) => void = () => {};
		function View() {
			const [n, setN] = useState(0);
			set = setN;
			useEffect(() => {
				log.push(`up${n}`);
				return () => log.push(`down${n}`);
			}, [n]);
			useEffect(() => {
				log.push("once");
			}, []);
			return <Text>{String(n)}</Text>;
		}
		instance.mount(<View />);
		set(0);
		set(1);
		await tick();
		expect(log).toEqual(["up0", "once", "down0", "up1"]);
	});

	test("useReducer, useMemo, useCallback, useRef, context", async () => {
		const { instance, patches } = harness();
		const Ctx = createContext("default");
		let dispatch: (a: string) => void = () => {};
		let computed = 0;
		function Inner() {
			const value = useContext(Ctx);
			return <Text>{value}</Text>;
		}
		function View() {
			const [s, d] = useReducer((state: string, action: string) => state + action, "");
			dispatch = d;
			const ref = useRef(0);
			ref.current++;
			const memo = useMemo(() => ++computed, []);
			const cb = useCallback(() => memo, [memo]);
			return (
				<Ctx.Provider value={`v${s}${cb()}${ref.current}`}>
					<Inner />
				</Ctx.Provider>
			);
		}
		instance.mount(<View />);
		expect(patches()[0].ops[0]).toMatchObject({ props: { text: "v11" } });
		dispatch("x");
		await tick();
		expect(patches()[1].ops).toEqual([{ op: "set_props", id: 1, props: { text: "vx12" } }]);
		expect(computed).toBe(1);
	});

	test("useAsync: a later call wins over an earlier one that resolves after it", async () => {
		const { instance, patches } = harness();
		const resolvers: Record<number, (v: string) => void> = {};
		let setId: (n: number) => void = () => {};
		function View() {
			const [id, set] = useState(1);
			setId = set;
			const { data, loading } = useAsync(() => new Promise<string>((resolve) => (resolvers[id] = resolve)), [id]);
			return <Text>{`${loading ? "loading" : "done"}:${data ?? "-"}`}</Text>;
		}
		instance.mount(<View />);
		await tick();
		setId(2);
		await tick();
		resolvers[2]("two");
		await tick();
		resolvers[1]("one");
		await tick();
		const last = patches().at(-1)!;
		expect(last.ops).toEqual([{ op: "set_props", id: 1, props: { text: "done:two" } }]);
	});

	test("useAsync reload and error", async () => {
		const { instance, patches } = harness();
		let calls = 0;
		let reload: () => void = () => {};
		function View() {
			const state = useAsync(async () => {
				calls++;
				if (calls === 1) throw new Error("bad");
				return calls;
			}, []);
			reload = state.reload;
			return <Text>{state.loading ? "loading" : state.error ? "error" : `ok${state.data}`}</Text>;
		}
		instance.mount(<View />);
		await tick();
		expect(patches().at(-1)!.ops[0]).toMatchObject({ props: { text: "error" } });
		reload();
		await tick();
		expect(patches().at(-1)!.ops[0]).toMatchObject({ props: { text: "ok2" } });
	});

	test("harness hooks re-render when gui_context arrives", async () => {
		const { instance, patches } = harness();
		function View() {
			const threads = useThreads({ projectRoot: "/a" });
			const auth = useAuth("github");
			return <Text>{`${threads.length}:${auth.loading ? "…" : auth.connected ? auth.accountLabel : "out"}`}</Text>;
		}
		instance.mount(<View />);
		expect(patches()[0].ops[0]).toMatchObject({ props: { text: "0:…" } });
		setContext("threads", [{ projectRoot: "/a" }, { projectRoot: "/b" }]);
		setContext("auth:github", { connected: true, accountLabel: "ramon" });
		await tick();
		expect(patches().at(-1)!.ops).toEqual([{ op: "set_props", id: 1, props: { text: "1:ramon" } }]);
		instance.unmount();
	});
});
