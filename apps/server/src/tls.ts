import { execFile } from "node:child_process";
import { X509Certificate } from "node:crypto";
import { promises as fs } from "node:fs";
import { isIP } from "node:net";
import path from "node:path";

import type { ServerConfig } from "./config.ts";

export type TlsMaterial = {
  key: Buffer;
  cert: Buffer;
};

function runOpenSsl(args: string[]): Promise<void> {
  return new Promise((resolve, reject) => {
    execFile("openssl", args, (error, _stdout, stderr) => {
      if (error) {
        reject(new Error(`openssl failed: ${stderr.trim() || error.message}`));
        return;
      }
      resolve();
    });
  });
}

async function fileExists(filePath: string): Promise<boolean> {
  try {
    await fs.access(filePath);
    return true;
  } catch {
    return false;
  }
}

function logFingerprint(cert: Buffer): void {
  const parsed = new X509Certificate(cert);
  console.log(`backend: certificate SHA-256 fingerprint: ${parsed.fingerprint256}`);
}

export async function ensureCertificate(config: ServerConfig): Promise<TlsMaterial> {
  const keyExists = await fileExists(config.keyPath);
  const certExists = await fileExists(config.certPath);

  if (keyExists && certExists) {
    const [key, cert] = await Promise.all([
      fs.readFile(config.keyPath),
      fs.readFile(config.certPath),
    ]);
    logFingerprint(cert);
    return { key, cert };
  }

  if (keyExists || certExists) {
    throw new Error(
      "TLS key/certificate pair is incomplete; refusing to overwrite existing files",
    );
  }

  if (config.customTls) {
    throw new Error("Configured TLS_CERT_PATH/TLS_KEY_PATH files do not exist");
  }

  const certDir = path.dirname(config.certPath);
  await fs.mkdir(certDir, { recursive: true, mode: 0o700 });

  const suffix = `${process.pid}.${Date.now()}`;
  const tmpKeyPath = path.join(certDir, `.server.key.${suffix}.tmp`);
  const tmpCertPath = path.join(certDir, `.server.crt.${suffix}.tmp`);

  const san = config.certNames
    .map((name) => `${isIP(name) === 0 ? "DNS" : "IP"}:${name}`)
    .join(",");

  try {
    await runOpenSsl([
      "req",
      "-x509",
      "-newkey",
      "rsa:2048",
      "-sha256",
      "-nodes",
      "-days",
      "3650",
      "-subj",
      `/CN=${config.certNames[0]}`,
      "-addext",
      `subjectAltName=${san}`,
      "-keyout",
      tmpKeyPath,
      "-out",
      tmpCertPath,
    ]);
    await fs.chmod(tmpKeyPath, 0o600);
    await fs.chmod(tmpCertPath, 0o644);
    await fs.rename(tmpKeyPath, config.keyPath);
    await fs.rename(tmpCertPath, config.certPath);
  } catch (error) {
    await Promise.allSettled([
      fs.rm(tmpKeyPath, { force: true }),
      fs.rm(tmpCertPath, { force: true }),
    ]);
    throw error;
  }

  const [key, cert] = await Promise.all([
    fs.readFile(config.keyPath),
    fs.readFile(config.certPath),
  ]);
  logFingerprint(cert);
  return { key, cert };
}
