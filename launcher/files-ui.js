const MB = 1024 * 1024;
const WINDOW = 5000;

const STEPS = {
  manifest: "Asking Mojang for the file list",
  version_meta: "Reading the version file list",
  client_jar: "The game's textures and models",
  asset_index: "Reading the list of sounds and languages",
  asset_objects: "Sounds, music and languages",
  java: "Java runtime from Mojang",
  reports: "Building the block list with Java, one time",
};

export function megabytes(bytes) {
  return `${(bytes / MB).toFixed(1)} MB`;
}

export function rate(samples, now) {
  const recent = samples.filter((sample) => now - sample.at <= WINDOW);
  const [first] = recent;
  const last = recent.at(-1);
  if (!first || last.at <= first.at || last.bytes <= first.bytes) return 0;
  return ((last.bytes - first.bytes) * 1000) / (last.at - first.at);
}

export function timeLeft(seconds) {
  if (!Number.isFinite(seconds) || seconds < 0) return "";
  if (seconds < 60) return `about ${Math.max(1, Math.ceil(seconds))} s left`;
  return `about ${Math.ceil(seconds / 60)} min left`;
}

export function filesView(progress, speed = 0) {
  if (progress.state === "failed")
    return {
      title: "Could not download the Minecraft files",
      detail: progress.message,
      percent: null,
    };
  if (progress.state !== "running") return null;
  const title = `Downloading Minecraft ${progress.version} from Mojang, only needed once`;
  const parts = [STEPS[progress.phase] ?? "Downloading"];
  if (
    (progress.phase === "asset_objects" || progress.phase === "java") &&
    progress.total > 0
  )
    parts.push(`${progress.done} of ${progress.total} files`);
  if (progress.bytes_total > 0)
    parts.push(
      `${megabytes(progress.bytes_done)} of ${megabytes(progress.bytes_total)}`,
    );
  if (speed > 0) {
    parts.push(`${megabytes(speed)}/s`);
    const left = timeLeft((progress.bytes_total - progress.bytes_done) / speed);
    if (left) parts.push(left);
  }
  return { title, detail: parts.join(", "), percent: progress.percent };
}
