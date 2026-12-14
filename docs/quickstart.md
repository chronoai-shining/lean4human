# Quickstart

**English** · [简体中文](quickstart.zh.md)

## Create and run your app

1. Clone Lean4Human or your fork.
2. Follow the local setup guide to install prerequisites and start Docker. From the repository root, run the registered development task. [Local setup and database options](../README.md#run-lean4human-locally)

   ```sh
   mise trust
   mise run app-dev
   ```

3. Open <http://localhost:5173/en/>. On the same origin, <http://localhost:5173/api/app> should return JSON with the values from `app.config.json`.

## Set the site palette

Edit `app.config.json` and restart the API. Reload the catalog and check the deployed values at `/api/app`.

Publish the branch containing that commit. The API image includes the saved defaults. [Deploy your app](deployment.md)
