import type { Pool, PoolClient } from "pg";

import type {
  Channel,
  InviteCreated,
  Message,
  Role,
  User,
} from "../../../packages/protocol/src/index.ts";
import { generateInviteToken, generateSessionToken, hashToken } from "./auth.ts";
import { AppError } from "./errors.ts";

export type StoredUser = User & {
  publicKey: Buffer;
};

type UserRow = {
  id: string;
  name: string;
  role: Role;
  created_at: Date | string;
  public_key?: Buffer;
};

type ChannelRow = {
  id: string;
  name: string;
  created_at: Date | string;
};

type MessageRow = {
  id: string;
  channel_id: string;
  author_id: string;
  author_name: string;
  client_id: string;
  content: string;
  created_at: Date | string;
};

type SessionAuthRow = {
  session_id: string;
  user_id: string;
  name: string;
  role: Role;
  created_at: Date | string;
};

function toIso(value: Date | string): string {
  return value instanceof Date ? value.toISOString() : new Date(value).toISOString();
}

function rowToUser(row: UserRow): User {
  return {
    id: String(row.id),
    name: row.name,
    role: row.role,
    createdAt: toIso(row.created_at),
  };
}

function rowToStoredUser(row: UserRow): StoredUser {
  if (row.public_key === undefined) {
    throw new Error("public_key missing from user query");
  }
  return {
    ...rowToUser(row),
    publicKey: row.public_key,
  };
}

function rowToChannel(row: ChannelRow): Channel {
  return {
    id: String(row.id),
    name: row.name,
    createdAt: toIso(row.created_at),
  };
}

function rowToMessage(row: MessageRow): Message {
  return {
    id: String(row.id),
    channelId: String(row.channel_id),
    author: { id: String(row.author_id), name: row.author_name },
    clientId: row.client_id,
    content: row.content,
    createdAt: toIso(row.created_at),
  };
}

async function insertSession(
  db: Pool | PoolClient,
  userId: string,
): Promise<{ token: string; sessionId: string; expiresAt: string }> {
  const token = generateSessionToken();
  const tokenHash = hashToken(token);
  const result = await db.query<{ id: string; expires_at: Date | string }>(
    `INSERT INTO sessions (user_id, token_hash, expires_at)
     VALUES ($1, $2, now() + interval '30 days')
     RETURNING id, expires_at`,
    [userId, tokenHash],
  );
  const row = result.rows[0];
  if (row === undefined) throw new Error("session insert returned no row");
  return {
    token,
    sessionId: String(row.id),
    expiresAt: toIso(row.expires_at),
  };
}

export async function findUserByPublicKey(
  pool: Pool,
  publicKey: Buffer,
): Promise<StoredUser | null> {
  const result = await pool.query<UserRow>(
    `SELECT id, name, role, created_at, public_key
     FROM users WHERE public_key = $1`,
    [publicKey],
  );
  const row = result.rows[0];
  return row === undefined ? null : rowToStoredUser(row);
}

export async function findUserById(
  pool: Pool,
  userId: string,
): Promise<StoredUser | null> {
  const result = await pool.query<UserRow>(
    `SELECT id, name, role, created_at, public_key
     FROM users WHERE id = $1`,
    [userId],
  );
  const row = result.rows[0];
  return row === undefined ? null : rowToStoredUser(row);
}

export async function createLoginSession(
  pool: Pool,
  userId: string,
): Promise<{ token: string; expiresAt: string }> {
  const session = await insertSession(pool, userId);
  return { token: session.token, expiresAt: session.expiresAt };
}

export async function authenticateToken(
  pool: Pool,
  token: string,
): Promise<{ sessionId: string; user: User } | null> {
  const tokenHash = hashToken(token);
  const result = await pool.query<SessionAuthRow>(
    `SELECT s.id AS session_id, u.id AS user_id, u.name, u.role, u.created_at
     FROM sessions s
     JOIN users u ON u.id = s.user_id
     WHERE s.token_hash = $1
       AND s.revoked_at IS NULL
       AND s.expires_at > now()`,
    [tokenHash],
  );
  const row = result.rows[0];
  if (row === undefined) return null;
  return {
    sessionId: String(row.session_id),
    user: {
      id: String(row.user_id),
      name: row.name,
      role: row.role,
      createdAt: toIso(row.created_at),
    },
  };
}

export async function revokeSession(
  pool: Pool,
  sessionId: string,
  userId: string,
): Promise<boolean> {
  const result = await pool.query(
    `UPDATE sessions SET revoked_at = now()
     WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL
     RETURNING id`,
    [sessionId, userId],
  );
  return result.rowCount !== null && result.rowCount > 0;
}

export async function createAdminUser(
  pool: Pool,
  name: string,
  publicKey: Buffer,
): Promise<User> {
  const result = await pool.query<UserRow>(
    `INSERT INTO users (name, name_lower, public_key, role)
     VALUES ($1, lower($1), $2, 'admin')
     RETURNING id, name, role, created_at, public_key`,
    [name, publicKey],
  );
  const row = result.rows[0];
  if (row === undefined) throw new Error("user insert returned no row");
  return rowToUser(row);
}

export async function createInvite(
  pool: Pool,
  createdBy: string,
  expiresInSeconds: number,
): Promise<InviteCreated> {
  const token = generateInviteToken();
  const tokenHash = hashToken(token);
  const result = await pool.query<{ id: string; expires_at: Date | string }>(
    `INSERT INTO invites (token_hash, created_by, expires_at)
     VALUES ($1, $2, now() + ($3 * interval '1 second'))
     RETURNING id, expires_at`,
    [tokenHash, createdBy, expiresInSeconds],
  );
  const row = result.rows[0];
  if (row === undefined) throw new Error("invite insert returned no row");
  return {
    id: String(row.id),
    token,
    expiresAt: toIso(row.expires_at),
  };
}

export async function registerUserWithInvite(
  pool: Pool,
  input: {
    name: string;
    publicKey: Buffer;
    inviteToken: string;
  },
): Promise<{ user: User; token: string; expiresAt: string }> {
  const tokenHash = hashToken(input.inviteToken);
  const client = await pool.connect();
  try {
    await client.query("BEGIN");
    const inviteResult = await client.query<{
      id: string;
      expires_at: Date | string;
      redeemed_at: Date | string | null;
      revoked_at: Date | string | null;
    }>(
      `SELECT id, expires_at, redeemed_at, revoked_at
       FROM invites WHERE token_hash = $1 FOR UPDATE`,
      [tokenHash],
    );
    const invite = inviteResult.rows[0];
    if (
      invite === undefined ||
      invite.redeemed_at !== null ||
      invite.revoked_at !== null ||
      new Date(invite.expires_at).getTime() <= Date.now()
    ) {
      throw new AppError(401, "invalid_invite", "invite is invalid or no longer usable");
    }
    const existingKey = await client.query<{ id: string }>(
      "SELECT id FROM users WHERE public_key = $1",
      [input.publicKey],
    );
    if (existingKey.rows[0] !== undefined) {
      throw new AppError(
        409,
        "identity_registered",
        "this Ed25519 identity is already registered",
      );
    }
    const existingName = await client.query<{ id: string }>(
      "SELECT id FROM users WHERE name_lower = lower($1)",
      [input.name],
    );
    if (existingName.rows[0] !== undefined) {
      throw new AppError(409, "name_taken", "name is already taken");
    }
    const userResult = await client.query<UserRow>(
      `INSERT INTO users (name, name_lower, public_key, role)
       VALUES ($1, lower($1), $2, 'member')
       RETURNING id, name, role, created_at, public_key`,
      [input.name, input.publicKey],
    );
    const userRow = userResult.rows[0];
    if (userRow === undefined) throw new Error("user insert returned no row");
    await client.query(
      `UPDATE invites
       SET redeemed_by = $1, redeemed_at = now()
       WHERE id = $2`,
      [userRow.id, invite.id],
    );
    const session = await insertSession(client, String(userRow.id));
    await client.query("COMMIT");
    return {
      user: rowToUser(userRow),
      token: session.token,
      expiresAt: session.expiresAt,
    };
  } catch (error) {
    await client.query("ROLLBACK").catch(() => undefined);
    if (error instanceof AppError) throw error;
    const pgError = error as { code?: string; constraint?: string };
    if (pgError.code === "23505") {
      if (pgError.constraint?.includes("public_key")) {
        throw new AppError(
          409,
          "identity_registered",
          "this Ed25519 identity is already registered",
        );
      }
      if (pgError.constraint?.includes("name_lower")) {
        throw new AppError(409, "name_taken", "name is already taken");
      }
    }
    throw error;
  } finally {
    client.release();
  }
}

export async function listChannels(pool: Pool): Promise<Channel[]> {
  const result = await pool.query<ChannelRow>(
    "SELECT id, name, created_at FROM channels ORDER BY id ASC",
  );
  return result.rows.map(rowToChannel);
}

export async function createChannel(
  pool: Pool,
  name: string,
  createdBy: string,
): Promise<Channel> {
  try {
    const result = await pool.query<ChannelRow>(
      `INSERT INTO channels (name, name_lower, created_by)
       VALUES ($1, lower($1), $2)
       RETURNING id, name, created_at`,
      [name, createdBy],
    );
    const row = result.rows[0];
    if (row === undefined) throw new Error("channel insert returned no row");
    return rowToChannel(row);
  } catch (error) {
    const pgError = error as { code?: string };
    if (pgError.code === "23505") {
      throw new AppError(409, "conflict", "channel name already exists");
    }
    throw error;
  }
}

export async function renameChannel(
  pool: Pool,
  channelId: string,
  name: string,
): Promise<Channel | null> {
  try {
    const result = await pool.query<ChannelRow>(
      `UPDATE channels SET name = $1, name_lower = lower($1)
       WHERE id = $2
       RETURNING id, name, created_at`,
      [name, channelId],
    );
    const row = result.rows[0];
    return row === undefined ? null : rowToChannel(row);
  } catch (error) {
    const pgError = error as { code?: string };
    if (pgError.code === "23505") {
      throw new AppError(409, "conflict", "channel name already exists");
    }
    throw error;
  }
}

export async function deleteChannel(
  pool: Pool,
  channelId: string,
): Promise<boolean> {
  const result = await pool.query(
    "DELETE FROM channels WHERE id = $1 RETURNING id",
    [channelId],
  );
  return result.rowCount !== null && result.rowCount > 0;
}

export async function channelExists(
  pool: Pool,
  channelId: string,
): Promise<boolean> {
  const result = await pool.query(
    "SELECT 1 FROM channels WHERE id = $1",
    [channelId],
  );
  return result.rows.length > 0;
}

export async function listMessages(
  pool: Pool,
  channelId: string,
  options: { before?: string; after?: string; limit: number },
): Promise<Message[]> {
  if (!(await channelExists(pool, channelId))) {
    throw new AppError(404, "not_found", "channel not found");
  }
  const baseSelect = `SELECT m.id, m.channel_id, m.author_id, u.name AS author_name,
                             m.client_id, m.content, m.created_at
                      FROM messages m
                      JOIN users u ON u.id = m.author_id`;
  let result;
  if (options.after !== undefined) {
    result = await pool.query<MessageRow>(
      `${baseSelect}
       WHERE m.channel_id = $1 AND m.id > $2
       ORDER BY m.id ASC LIMIT $3`,
      [channelId, options.after, options.limit],
    );
    return result.rows.map(rowToMessage);
  }
  if (options.before !== undefined) {
    result = await pool.query<MessageRow>(
      `${baseSelect}
       WHERE m.channel_id = $1 AND m.id < $2
       ORDER BY m.id DESC LIMIT $3`,
      [channelId, options.before, options.limit],
    );
    return result.rows.map(rowToMessage).reverse();
  }
  result = await pool.query<MessageRow>(
    `${baseSelect}
     WHERE m.channel_id = $1
     ORDER BY m.id DESC LIMIT $2`,
    [channelId, options.limit],
  );
  return result.rows.map(rowToMessage).reverse();
}

export async function createMessage(
  pool: Pool,
  input: {
    channelId: string;
    author: { id: string; name: string };
    clientId: string;
    content: string;
  },
): Promise<{ message: Message; duplicate: boolean }> {
  if (!(await channelExists(pool, input.channelId))) {
    throw new AppError(404, "not_found", "channel not found");
  }
  const inserted = await pool.query<MessageRow>(
    `INSERT INTO messages (channel_id, author_id, client_id, content)
     VALUES ($1, $2, $3, $4)
     ON CONFLICT (channel_id, author_id, client_id) DO NOTHING
     RETURNING id, channel_id, author_id, client_id, content, created_at`,
    [input.channelId, input.author.id, input.clientId, input.content],
  );
  const newRow = inserted.rows[0];
  if (newRow !== undefined) {
    return {
      duplicate: false,
      message: {
        id: String(newRow.id),
        channelId: String(newRow.channel_id),
        author: input.author,
        clientId: newRow.client_id,
        content: newRow.content,
        createdAt: toIso(newRow.created_at),
      },
    };
  }
  const existing = await pool.query<MessageRow>(
    `SELECT id, channel_id, author_id, client_id, content, created_at
     FROM messages
     WHERE channel_id = $1 AND author_id = $2 AND client_id = $3`,
    [input.channelId, input.author.id, input.clientId],
  );
  const row = existing.rows[0];
  if (row === undefined) {
    throw new AppError(404, "not_found", "channel not found");
  }
  return {
    duplicate: true,
    message: {
      id: String(row.id),
      channelId: String(row.channel_id),
      author: input.author,
      clientId: row.client_id,
      content: row.content,
      createdAt: toIso(row.created_at),
    },
  };
}

export async function deleteMessage(
  pool: Pool,
  messageId: string,
  requester: { id: string; role: Role },
): Promise<{ id: string; channelId: string }> {
  const found = await pool.query<{ id: string; channel_id: string; author_id: string }>(
    "SELECT id, channel_id, author_id FROM messages WHERE id = $1",
    [messageId],
  );
  const row = found.rows[0];
  if (row === undefined) {
    throw new AppError(404, "not_found", "message not found");
  }
  if (requester.role !== "admin" && String(row.author_id) !== requester.id) {
    throw new AppError(403, "forbidden", "you may only delete your own messages");
  }
  const deleted = await pool.query<{ id: string; channel_id: string }>(
    "DELETE FROM messages WHERE id = $1 RETURNING id, channel_id",
    [messageId],
  );
  const deletedRow = deleted.rows[0];
  if (deletedRow === undefined) {
    throw new AppError(404, "not_found", "message not found");
  }
  return { id: String(deletedRow.id), channelId: String(deletedRow.channel_id) };
}

