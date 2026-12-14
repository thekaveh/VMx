import { fileURLToPath } from "node:url";
import ts from "typescript";
import { describe, expect, it } from "vitest";

// Asks the TypeScript language service for the completions an editor shows
// inside the property-name string of each helper (ADR-0344).
// TypeScript names files with forward slashes (C:\ becomes C:/ on Windows) and
// asks the host for that spelling; the probe must use it too, or the host
// never returns the probe text there.
const forwardSlashes = (name: string): string => name.replace(/\\/g, "/");
const probe = forwardSlashes(fileURLToPath(new URL("./__completionProbe.ts", import.meta.url)));
const source = `import { isPropertyChanged } from "../../../src/messages/predicates.js";
import { whenPropertyChanged } from "../../../src/messages/whenPropertyChanged.js";
import { MessageHub } from "../../../src/services/messageHub.js";
import type { IMessage } from "../../../src/messages/types.js";
class Editor { model = 1; isValid = true; }
const editor = new Editor();
declare const message: IMessage;
whenPropertyChanged(new MessageHub(), editor, "");
isPropertyChanged(message, { sender: editor, propertyName: "" });
`;

function completionsAfter(marker: string): string[] {
  const options: ts.CompilerOptions = {
    module: ts.ModuleKind.NodeNext,
    moduleResolution: ts.ModuleResolutionKind.NodeNext,
    target: ts.ScriptTarget.ES2020,
    strict: true,
    types: [],
  };
  const host: ts.LanguageServiceHost = {
    getScriptFileNames: () => [probe],
    getScriptVersion: () => "1",
    getScriptSnapshot: (file) => {
      const text = file === probe ? source : ts.sys.readFile(file);
      return text === undefined ? undefined : ts.ScriptSnapshot.fromString(text);
    },
    getCurrentDirectory: () => forwardSlashes(process.cwd()),
    getCompilationSettings: () => options,
    getDefaultLibFileName: (o) => ts.getDefaultLibFilePath(o),
    fileExists: (file) => file === probe || ts.sys.fileExists(file),
    readFile: (file) => (file === probe ? source : ts.sys.readFile(file)),
  };
  const service = ts.createLanguageService(host);
  const position = source.indexOf(marker) + marker.length;
  const result = service.getCompletionsAtPosition(probe, position, {});
  return (result?.entries ?? []).map((entry) => entry.name).sort();
}

describe("typed property names", () => {
  it("offers the sender's keys in whenPropertyChanged", () => {
    expect(completionsAfter('editor, "')).toEqual(["isValid", "model"]);
  });

  it("offers the sender's keys in isPropertyChanged", () => {
    expect(completionsAfter('propertyName: "')).toEqual(["isValid", "model"]);
  });
});
