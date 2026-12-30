import { loadDatabaseUrl } from "./config.ts";
import { createPool, runMigrations } from "./db.ts";
import { createAdminUser } from "./store.ts";
import { parsePublicKey, validateUserName } from "./validation.ts";

const USAGE = `Usage:
  admin-cli create-admin --name <name> --public-key <64-hex-chars>

Requires DATABASE_URL in the environment. Runs pending SQL migrations first.
The Ed25519 public key is the raw 32-byte key encoded as 64 hex characters.`;

function parseArgs(argv: string[]): { name: string; publicKey: string } {
  if (argv.length !== 5 || argv[0] !== "create-admin") {
    throw new Error(USAGE);
  }
  let name: string | undefined;
  let publicKey: string | undefined;
  for (let i = 1; i < argv.length; i += 2) {
    const flag = argv[i];
    const value = argv[i + 1];
    if (value === undefined) throw new Error(USAGE);
    if (flag === "--name") name = value;
    else if (flag === "--public-key") publicKey = value;
    else throw new Error(USAGE);
  }
  if (name === undefined || publicKey === undefined) throw new Error(USAGE);
  return { name, publicKey };
}

async function main(): Promise<void> {
  const parsed = parseArgs(process.argv.slice(2));
  const name = validateUserName(parsed.name);
  const publicKey = parsePublicKey(parsed.publicKey);
  const databaseUrl = loadDatabaseUrl(process.env);
  const pool = createPool(databaseUrl);
  try {
    await runMigrations(pool);
    const user = await createAdminUser(pool, name, publicKey);
    console.log(`created admin user ${user.id} (${user.name})`);
  } catch (error) {
    const pgError = error as { code?: string; constraint?: string };
    if (pgError.code === "23505") {
      if (pgError.constraint?.includes("public_key")) {
        throw new Error("this Ed25519 identity is already registered");
      }
      if (pgError.constraint?.includes("name_lower")) {
        throw new Error("name is already taken");
      }
    }
    throw error;
  } finally {
    await pool.end();
  }
}

main().catch((error: unknown) => {
  const message = error instanceof Error ? error.message : String(error);
  console.error(`admin-cli: ${message}`);
  process.exitCode = 1;
});
