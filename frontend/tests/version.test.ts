import assert from "node:assert/strict";
import { test } from "node:test";
import { shownVersion } from "../src/lib/version.ts";

test("a commit shows as its first 12 characters", () => {
  assert.equal(
    shownVersion("325007346f9f20a1479a4ba2d7a3d9ca18b9b71d"),
    "325007346f9f",
  );
  assert.equal(shownVersion("f78ee3c"), "f78ee3c");
});

test("a release's version shows with a v, once", () => {
  assert.equal(shownVersion("1.4.0"), "v1.4.0");
  assert.equal(shownVersion("v1.4.0-rc.1"), "v1.4.0-rc.1");
  assert.equal(shownVersion("0.0.0"), "v0.0.0");
  // Digits alone are a version, not a commit.
  assert.equal(shownVersion("20261229"), "v20261229");
  assert.equal(shownVersion("gitimage"), "gitimage");
});
