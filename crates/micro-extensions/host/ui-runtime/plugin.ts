// Lets extension files be `.tsx`: Bun is told to compile them with `@micro/ui` as the JSX runtime,
// whatever tsconfig (or none) sits beside them.

import { plugin } from "bun";

const PRAGMA = "/** @jsxRuntime automatic @jsxImportSource @micro/ui */ ";

let installed = false;

export function installJsxPlugin(): void {
	if (installed) {
		return;
	}
	installed = true;
	plugin({
		name: "micro-jsx",
		setup(build) {
			build.onLoad({ filter: /\.[jt]sx$/ }, async ({ path }) => {
				if (path.includes("/node_modules/") || path.includes("\\node_modules\\")) {
					return undefined;
				}
				const source = await Bun.file(path).text();
				return { contents: source.includes("@jsxImportSource") ? source : PRAGMA + source, loader: path.endsWith(".jsx") ? "jsx" : "tsx" };
			});
		},
	});
}

installJsxPlugin();
