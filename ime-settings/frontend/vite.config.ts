import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath, URL } from "node:url";

// 产物供 Rust rust-embed 内嵌到 exe，使用相对路径资源，保证任意端口可访问
export default defineConfig({
  plugins: [react(), tailwindcss()],
  base: "./",
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  build: {
    outDir: "dist",
    // 【沙箱注意】本机沙箱把删除操作改写到 safe-delete shim，偶发
    // `genie-trash ETIMEDOUT`，导致 vite 在「清空 outDir」这一步失败 ——
    // 更坑的是此时 dist 可能已被清空一半（实测 assets 被清空、构建失败、旧产物全丢）。
    // 设 VITE_NO_EMPTY=1 可跳过清空。
    // ⚠️ 跳过前务必确认 dist 本身是干净的，否则旧资源残留会让
    // `_deploy_settings.py` 的内嵌一致性校验直接拒绝部署。
    emptyOutDir: process.env.VITE_NO_EMPTY !== "1",
  },
});
