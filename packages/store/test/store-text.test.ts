import { test } from "node:test";
import assert from "node:assert/strict";
import { sandbox } from "./helpers.js";

// A text with an unpaired UTF-16 surrogate is refused like any other value its key cannot hold: it is not written, the stored
// value stays, and the write reports the problem at the key (config CFG-SCH-120, CFG-SCH-121), so no projection holds one.
const UNPAIRED = "holds an unpaired UTF-16 surrogate, which is not valid text";
type Refused = { ok: boolean; issues?: { path: string; message: string }[] };

// @spec STORE-SET-002, CFG-SCH-120
test("a write of a text with an unpaired surrogate is refused at its key and leaves the stored value", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    const { name } = s.config().cohost;
    const ignored = s.config().chat.ignore_users;
    for (const half of ["\ud83d", "a\udc00b"]) {
      const key = s.setKey("cohost.name", half) as Refused;
      assert.equal(key.ok, false);
      assert.deepEqual(key.issues, [{ path: "cohost.name", message: UNPAIRED }]);
      const section = s.write({ sections: { chat: { ignore_users: ["ok", half] } } }) as Refused;
      assert.equal(section.ok, false);
      assert.deepEqual(section.issues, [{ path: "chat.ignore_users.1", message: UNPAIRED }]);
    }
    assert.equal(s.config().cohost.name, name);
    assert.deepEqual(s.config().chat.ignore_users, ignored);
  } finally { s.close(); }
});

// @spec STORE-SET-002, CFG-SCH-120, CFG-SCH-121
test("a write of an emotion map with an unpaired surrogate in a value or a name is refused", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    const value = s.write({ expressions: { vmc: { happy: "\ud83d" } } }) as Refused;
    assert.equal(value.ok, false);
    assert.deepEqual(value.issues, [{ path: "expressions.vmc.happy", message: UNPAIRED }]);
    const name = s.write({ expressions: { vmc: { "h\udc00": "x" } } }) as Refused;
    assert.equal(name.ok, false);
    assert.deepEqual(name.issues, [{ path: "expressions.vmc.h\udc00", message: UNPAIRED }]);
  } finally { s.close(); }
});
