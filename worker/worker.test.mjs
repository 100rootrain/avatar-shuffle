// 실행: node --test worker/worker.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import worker from "./worker.mjs";

const SLOT = 30 * 60 * 1000;
const START = Date.parse("2027-01-01T00:00:00+09:00");
const INTERVALS = [1, ...Array.from({ length: 24 }, (_, i) => (i + 1) * 2)]; // 30분, 1~24시간
const photos = (count) => Array.from({ length: count }, (_, i) => `p${i}`);

/** 가짜 Gravatar. 받은 요청 수, 지금 사진, 바꾼 순서를 기억한다. */
function gravatar(ids, current, status = 200) {
  const fake = { ids, current, calls: 0, changes: [] };
  globalThis.fetch = async (url, init = {}) => {
    fake.calls++;
    assert.equal(init.headers.Authorization, "Bearer token");
    if (status !== 200) return new Response('{"error":"expired"}', { status });
    const chosen = url.match(/^https:\/\/api\.gravatar\.com\/v3\/me\/avatars\/(\w+)\/email$/);
    if (!chosen) {
      assert.equal(url, "https://api.gravatar.com/v3/me/avatars?selected_email_hash=hash");
      return Response.json(fake.ids.map((image_id) => ({ image_id, selected: image_id === fake.current })));
    }
    assert.equal(init.method, "POST");
    assert.deepEqual(JSON.parse(init.body), { email_hash: "hash" });
    fake.current = chosen[1];
    fake.changes.push(chosen[1]);
    return Response.json({});
  };
  return fake;
}

const run = (slot, every) =>
  worker.scheduled(
    { scheduledTime: START + slot * SLOT },
    { GRAVATAR_TOKEN: "token", EMAIL_HASH: "hash", START: String(START), EVERY: String(every) },
  );

test("25가지 주기의 간격을 지키고, 차례가 아니면 Gravatar를 부르지 않는다", async () => {
  for (const every of INTERVALS) {
    const fake = gravatar(photos(5), "p0");
    const turns = [];
    for (let slot = 1; slot <= 480; slot++) {
      const before = fake.calls;
      await run(slot, every);
      if (fake.calls > before) turns.push(slot);
    }
    assert.deepEqual(turns, Array.from({ length: Math.floor(480 / every) }, (_, i) => (i + 1) * every));
    assert.equal(fake.changes.length, turns.length);
  }
});

test("6시간이면 자정부터 00, 06, 12, 18시에 바꾼다", async () => {
  const fake = gravatar(photos(3), "p0");
  const hours = new Set();
  for (let slot = 1; slot <= 48 * 7; slot++) {
    const before = fake.calls;
    await run(slot, 12);
    if (fake.calls > before) hours.add(new Date(START + slot * SLOT).toLocaleTimeString("en-GB", { timeZone: "Asia/Seoul" }));
  }
  assert.deepEqual([...hours].sort(), ["00:00:00", "06:00:00", "12:00:00", "18:00:00"]);
});

test("한 바퀴 동안 한 번씩 나오고, 이어지지 않고, 바퀴마다 순서가 달라진다", async () => {
  for (let count = 2; count <= 12; count++) {
    const fake = gravatar(photos(count), "p0");
    for (let slot = count; slot < count * 201; slot++) await run(slot, 1);
    const orders = new Set();
    for (let i = 0; i < fake.changes.length; i += count) {
      const round = fake.changes.slice(i, i + count);
      assert.equal(new Set(round).size, count);
      orders.add(round.join());
    }
    // 2장은 번갈아 나오는 수밖에 없다
    assert.ok(orders.size > (count > 3 ? 20 : count > 2 ? 1 : 0), `${count}장: 순서 ${orders.size}가지`);
    ["p0", ...fake.changes].reduce((before, after) => (assert.notEqual(before, after), after));
  }
});

test("바퀴 중간에 사진을 더하거나 지워도 있는 사진 중에서 다른 것으로 바꾼다", async () => {
  const fake = gravatar(photos(4), "p0");
  for (let slot = 1; slot < 400; slot++) {
    if (slot % 7 === 0) fake.ids = photos(2 + (slot % 9));
    const before = fake.current;
    await run(slot, 1);
    assert.ok(fake.ids.includes(fake.current));
    assert.notEqual(fake.current, before);
  }
});

test("사진이 두 장 미만이면 그대로 둔다", async () => {
  for (const [ids, current] of [[[], null], [["p0"], "p0"], [["p0"], null]]) {
    const fake = gravatar(ids, current); // fetch를 바꿔 끼우므로 돌릴 때마다 새로 만든다
    await run(1, 1);
    assert.equal(fake.calls, 1);
    assert.deepEqual(fake.changes, []);
  }
});

test("Gravatar가 거절하면 실행 기록에 실패로 남게 예외를 던진다", async () => {
  gravatar(photos(3), "p0", 401);
  await assert.rejects(run(1, 1), /Gravatar 401.*expired/);
});
