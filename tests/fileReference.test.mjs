import assert from "node:assert/strict";
import test from "node:test";
import { fileReference, relativeFile, downloadLink } from "../src/components/ade/fileReference.ts";

test("Markdown paths preserve drive, filename and position", () => {
  for (const [input, path, line, column] of [
    ["D:/SAA/Source/Game.cpp#L350", "D:/SAA/Source/Game.cpp", 350],
    ["D:%5CSAA%5CGame.cpp#L7-L13", "D:\\SAA\\Game.cpp", 7],
    ["/D:/SAA/Source/Game.h:3:8", "D:/SAA/Source/Game.h", 3, 8],
    ["Game.cpp:42", "Game.cpp", 42],
    ["file:///D:/SAA/测试%20报告.pdf", "D:/SAA/测试 报告.pdf"],
    ["Saved/Results.json", "Saved/Results.json"],
    ["sandbox:/workspace/shared/downloads/report%20v1.zip", "/workspace/shared/downloads/report v1.zip"],
    ["/workspace/Repo/file.ts#L50", "/workspace/Repo/file.ts", 50],
    ["docs/dungeon_local_rules.md", "docs/dungeon_local_rules.md"],
    ["./Docs/test%23a.md#heading", "./Docs/test#a.md"],
  ]) {
    assert.deepEqual(fileReference(input), { path, line, column });
  }
});

test("reader resolves sibling files against the current document", () => {
  const loc = { path: "../src/test.ts", line: 3 };
  assert.deepEqual(relativeFile("/workspace/repo/docs/a.md", loc), { path: "/workspace/repo/src/test.ts", line: 3 });
  assert.equal(relativeFile("D:\\Repo\\docs\\a.md", loc).path, "D:/Repo/src/test.ts");
  assert.equal(relativeFile("docs/a.md", { path: "/workspace/r.md" }).path, "/workspace/r.md");
  assert.ok(downloadLink("https://files.oaiusercontent.com/abc.md?token=x"));
  assert.equal(downloadLink("https://files.oaiusercontent.com.example.org/x"), false);
  assert.equal(downloadLink("https://example.org/a.md"), false);
});

test("URLs, fragments and commands stay out of local file handling", () => {
  for (const input of ["https://example.org/demo.cpp", "mailto:a@b.co", "#heading",
    "javascript:alert(1)", "file://server/share", "//host/path", "data:text/plain,x"]) {
    assert.equal(fileReference(input), null);
  }
  for (const input of ["run()", "git diff src/a.ts", "npm run build", "Foo.Bar"]) {
    assert.equal(fileReference(input, true), null);
  }
  assert.equal(fileReference("Saved/report%20.json", true).path, "Saved/report%20.json");
  assert.equal(fileReference("Source/Game.cpp:77", true).line, 77);
});
