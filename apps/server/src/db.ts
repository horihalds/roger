import { promises as fs } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { Pool, type PoolClient } from "pg";

const MIGRATION_LOCK_KEY = 684_718_191;
const MIGRATION_FILE = /^(\d{4})_[a-z0-9_]+\.sql$/;

export function createPool(databaseUrl: string): Pool {
  const pool = new Pool({
    connectionString: databaseUrl,
    max: 10,
    connectionTimeoutMillis: 5_000,
    idleTimeoutMillis: 10_000,
  });
  pool.on("error", (error) => {
    // Idle client errors must not crash the process or log connection secrets.
    console.error(`backend: database pool error: ${error.name}`);
  });
  return pool;
}

export async function runMigrations(pool: Pool): Promise<void> {
  const migrationsDir = fileURLToPath(new URL("../migrations/", import.meta.url));
  const names = (await fs.readdir(migrationsDir))
    .filter((name) => MIGRATION_FILE.test(name))
    .sort();
  const seen = new Set<number>();
  let previous = -1;
  for (const name of names) {
    const match = MIGRATION_FILE.exec(name);
    if (match === null) throw new Error(`invalid migration filename: ${name}`);
    const number = Number(match[1]);
    if (!Number.isSafeInteger(number) || seen.has(number)) {
      throw new Error(`duplicate migration number in ${name}`);
    }
    if (number <= previous) {
      throw new Error(`migration numbers are not strictly increasing at ${name}`);
    }
    seen.add(number);
    previous = number;
  }

  const client: PoolClient = await pool.connect();
  try {
    await client.query("SELECT pg_advisory_lock($1)", [MIGRATION_LOCK_KEY]);
    try {
      await client.query(
        "CREATE TABLE IF NOT EXISTS schema_migrations (version TEXT PRIMARY KEY, applied_at TIMESTAMPTZ NOT NULL DEFAULT now())",
      );
      const appliedResult = await client.query<{ version: string }>(
        "SELECT version FROM schema_migrations",
      );
      const applied = new Set(appliedResult.rows.map((row) => row.version));
      for (const name of names) {
        if (applied.has(name)) continue;
        const sql = await fs.readFile(path.join(migrationsDir, name), "utf8");
        await client.query("BEGIN");
        try {
          await client.query(sql);
          await client.query(
            "INSERT INTO schema_migrations (version) VALUES ($1)",
            [name],
          );
          await client.query("COMMIT");
        } catch (error) {
          await client.query("ROLLBACK");
          throw error;
        }
      }
    } finally {
      await client
        .query("SELECT pg_advisory_unlock($1)", [MIGRATION_LOCK_KEY])
        .catch(() => undefined);
    }
  } finally {
    client.release();
  }
}
