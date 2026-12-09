import { test } from "node:test";
import assert from "node:assert/strict";
import { conformance } from "./suite.js";

for (const taken of ["full", "lan"] as const) {
  conformance(`a listener that cannot bind: the ${taken} port is taken`, { taken }, (server) => {
    // @spec DASH-HOST-003
    test("the server logs one fatal line naming the address and port it could not bind, and exits non-zero", () => {
      const s = server();
      const where = taken === "full" ? `127.0.0.1:${s.port}` : `0.0.0.0:${s.lanPort}`;
      assert.ok(s.exit && s.exit.code !== null && s.exit.code !== 0, `a non-zero exit code: ${JSON.stringify(s.exit)}`);
      const lines = [...s.stdout, ...s.stderr.join("").split("\n")];
      const fatal = lines.filter((l) => /fatal/i.test(l) && l.includes(where));
      assert.equal(fatal.length, 1, `one fatal line naming ${where}: ${JSON.stringify(lines)}`);
    });
  });
}
