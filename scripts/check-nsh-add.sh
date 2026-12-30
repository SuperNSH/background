#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(cargo metadata --no-deps --format-version 1 | jq -er '.packages[] | select(.name == "nsh-background") | .version')
package=$PWD/target/package/nsh-background-$version
if [ ! -d "$package" ]; then
  [ -f "$package.crate" ] || { echo "missing $package.crate; run scripts/publish-crates.sh verify first" >&2; exit 1; }
  tar xzf "$package.crate" -C target/package
fi

app=$(mktemp -d)
trap 'rm -rf "$app"' EXIT
cd "$app"
echo '{ "name": "consumer", "id": "dev.supernsh.consumer", "entry": "App.tsx" }' > nsh.json
cat > App.tsx <<'TSX'
import { mount, Text } from "nsh";
import { BackgroundFetch, webBackend, Workmanager } from "nsh-background";
import { memoryBackend } from "nsh-background/memory";
import { rustBackend } from "nsh-background/rust";

const backend = memoryBackend();
const fetch = new BackgroundFetch({ backend });
const work = new Workmanager({ backend });
const label = `${typeof fetch.configure}:${typeof work.registerOneOffTask}:${typeof rustBackend}:${typeof webBackend}`;

mount(() => <Text>{label}</Text>);
TSX
nsh init .
nsh add --path "$package"
nsh check
grep -q 'nextEvent(): Promise<NativeTaskEvent | null>;' .nsh/types/nsh-background/native.d.ts
grep -q 'registerOneOffTask(uniqueName: string, taskName: string, options?: NativeOneOffOptions | null): Promise<void>;' .nsh/types/nsh-background/native.d.ts
nsh build
sed -i.bak 's/rustBackend/rustBackendd/g' App.tsx
if nsh check > check.log 2>&1; then echo "nsh check accepted a misspelled import" >&2; exit 1; fi
grep -q "rustBackendd" check.log
