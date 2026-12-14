# 快速开始

[English](quickstart.md) · **简体中文**

## 创建并运行应用

1. 克隆 Lean4Human 或你的 fork。
2. 按本地启动说明准备工具并启动本机 Docker。在新仓库根目录运行已登记的开发命令。[本地启动与数据库选项](../README.zh.md#本地启动)

   ```sh
   mise trust
   mise run app-dev
   ```

3. 打开 <http://localhost:5173/zh/> 浏览题库。通过同源的 <http://localhost:5173/api/app> 读取 `app.config.json` 中的配置。

## 设置站点配色

修改 `app.config.json` 并重启 API。重新打开题库，通过 `/api/app` 核对配置。

发布包含该提交的分支。API 镜像会包含保存的默认配置。[部署应用](deployment.zh.md)
