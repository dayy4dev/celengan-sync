import { defineConfig } from "@neon/config/v1";

export default defineConfig({
  preview: {
    realtime: {
      allowedOrigins: [
        "http://localhost:5173",
        "http://localhost:4173",
        "http://127.0.0.1:5173",
      ],
    },
  },
  auth: true,
  aiGateway: true,
  functions: {
    hello: { name: "Hello World", source: "./hello.ts" },
    api: {
      name: "Celengan API",
      source: "./functions/api.ts",
      env: {
        REALTIME_SEALING_SECRET: {
          value: process.env.REALTIME_SEALING_SECRET,
          required: true,
        },
        // Lets the storage routes accept the backend-issued HS256 token (dev-login sessions).
        JWT_SECRET: {
          value: process.env.JWT_SECRET,
          required: true,
        },
        // Guards the orphaned-upload sweep; unset means the endpoint always answers 403.
        STORAGE_PRUNE_SECRET: {
          value: process.env.STORAGE_PRUNE_SECRET,
          required: false,
        },
      },
    },
  },
  buckets: {
    uploads: { access: "private" },
  },
  branch: (branch) => {
    if (branch.isDefault) {
      return {};
    }
    if (!branch.exists) {
      return { ttl: "7d" };
    }
    return {};
  },
});
