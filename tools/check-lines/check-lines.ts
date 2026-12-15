// The line gate: no source file is longer than 200 lines.
//
// Files that were already longer when the gate arrived are listed with their
// length in line-limit.json. Such a file may shrink and may not grow, and a
// file that is not listed may not pass 200 lines. After splitting a file run
// `bun tools/check-lines/check-lines.ts --update` to write the new, lower
// numbers down.
//
// Only Bun's standard library is used, run as: bun check-lines.ts [--update] [root]

import { readdir } from "node:fs/promises";
import { join, relative } from "node:path";

enum Limit {
  Lines = 200,
}

enum SourceExtension {
  Rust = ".rs",
  Nix = ".nix",
  TypeScript = ".ts",
  TypeScriptReact = ".tsx",
  JavaScript = ".js",
  ModuleJavaScript = ".mjs",
  Python = ".py",
  Shell = ".sh",
  Wit = ".wit",
  C = ".c",
  Cpp = ".cpp",
  Header = ".h",
  Css = ".css",
}

enum SkippedDirectory {
  Git = ".git",
  NodeModules = "node_modules",
  Target = "target",
  Result = "result",
  Dist = "dist",
  Build = "build",
  Direnv = ".direnv",
}

type Baseline = Record<string, number>;

class LineGate {
  private readonly baselinePath: string;

  constructor(
    private readonly root: string,
    private readonly gateDirectory: string,
  ) {
    this.baselinePath = join(gateDirectory, "line-limit.json");
  }

  /** Every source file under the root, with its number of lines. */
  async measure(): Promise<Baseline> {
    const extensions = new Set<string>(Object.values(SourceExtension));
    const skipped = new Set<string>(Object.values(SkippedDirectory));
    const lengths: Baseline = {};
    const visit = async (directory: string): Promise<void> => {
      for (const entry of await readdir(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) {
          if (!skipped.has(entry.name)) await visit(path);
        } else if (entry.isFile() && extensions.has(LineGate.extensionOf(entry.name))) {
          lengths[relative(this.root, path)] = LineGate.countLines(await Bun.file(path).text());
        }
      }
    };
    await visit(this.root);
    return lengths;
  }

  static extensionOf(name: string): string {
    const dot = name.lastIndexOf(".");
    return dot < 0 ? "" : name.slice(dot);
  }

  static countLines(text: string): number {
    if (text.length === 0) return 0;
    const newlines = text.split("\n").length - 1;
    return text.endsWith("\n") ? newlines : newlines + 1;
  }

  async readBaseline(): Promise<Baseline> {
    const file = Bun.file(this.baselinePath);
    return (await file.exists()) ? ((await file.json()) as Baseline) : {};
  }

  /** The baseline a clean tree needs: every file still over the limit. */
  static longFiles(lengths: Baseline): Baseline {
    const entries = Object.entries(lengths)
      .filter(([, lines]) => lines > Limit.Lines)
      .sort(([left], [right]) => left.localeCompare(right));
    return Object.fromEntries(entries);
  }

  /** Human-readable complaints; empty when the gate passes. */
  static problems(lengths: Baseline, baseline: Baseline): string[] {
    const found: string[] = [];
    for (const [path, lines] of Object.entries(lengths)) {
      const allowed = baseline[path];
      if (allowed === undefined && lines > Limit.Lines) {
        found.push(`${path}: ${lines} lines, over ${Limit.Lines}; split it by purpose`);
      } else if (allowed !== undefined && lines > allowed) {
        found.push(`${path}: grew from ${allowed} to ${lines} lines; baselined files may not grow`);
      }
    }
    for (const [path, allowed] of Object.entries(baseline)) {
      const lines = lengths[path];
      if (lines === undefined) found.push(`${path}: baselined but gone; run --update`);
      else if (lines < allowed) found.push(`${path}: now ${lines} lines, baseline says ${allowed}; run --update`);
    }
    return found;
  }

  async run(update: boolean): Promise<number> {
    const lengths = await this.measure();
    if (update) {
      const longFiles = LineGate.longFiles(lengths);
      await Bun.write(this.baselinePath, `${JSON.stringify(longFiles, null, 2)}\n`);
      console.log(`line-limit.json: ${Object.keys(longFiles).length} files over ${Limit.Lines} lines`);
      return 0;
    }
    const problems = LineGate.problems(lengths, await this.readBaseline());
    for (const problem of problems) console.error(problem);
    if (problems.length > 0) console.error(`\n${problems.length} problem(s); the limit is ${Limit.Lines} lines per file`);
    return problems.length > 0 ? 1 : 0;
  }
}

const positional = Bun.argv.slice(2).filter((argument) => !argument.startsWith("--"));
const gate = new LineGate(positional[0] ?? process.cwd(), import.meta.dir);
process.exit(await gate.run(Bun.argv.includes("--update")));
