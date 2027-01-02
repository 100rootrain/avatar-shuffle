// avatar-shuffle의 Cloudflare Worker. 앱이 사용자의 계정에 올린다 (src/cloudflare.rs).
// 30분마다 깨어나고, 바꿀 차례일 때만 Gravatar에서 다른 사진을 무작위로 고른다.
import { createHash } from "node:crypto";

const API = "https://api.gravatar.com/v3/me/avatars";
const SLOT = 30 * 60 * 1000;

export default {
  async scheduled(controller, env) {
    const every = Number(env.EVERY);
    const slot = Math.round((controller.scheduledTime - Number(env.START)) / SLOT);
    if (slot % every) return;

    const call = async (path, init) => {
      const headers = { Authorization: `Bearer ${env.GRAVATAR_TOKEN}`, "Content-Type": "application/json" };
      const response = await fetch(API + path, { ...init, headers });
      if (!response.ok) throw new Error(`Gravatar ${response.status}: ${await response.text()}`);
      return response;
    };
    const photos = await (await call(`?selected_email_hash=${env.EMAIL_HASH}`)).json();
    if (photos.length < 2) return; // 앱에도 두 장부터 바뀐다고 적혀 있다
    const next = pick(slot / every, photos, env.START);
    await call(`/${next.image_id}/email`, { method: "POST", body: JSON.stringify({ email_hash: env.EMAIL_HASH }) });
  },
};

// 순서를 저장하지 않고 계산한다. 한 바퀴 안에서는 늘 같은 순서라 모든 사진이 한 번씩 나오고, 바퀴가 바뀌면 새로 섞인다.
function pick(turn, photos, seed) {
  const round = Math.floor(turn / photos.length);
  const order = photos
    .map((photo) => [createHash("sha256").update(`${seed}:${round}:${photo.image_id}`).digest("hex"), photo])
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([, photo]) => photo);
  const next = order[turn % order.length];
  return next.selected ? order[(turn + 1) % order.length] : next; // 지금 사진이면 그다음 사진
}
