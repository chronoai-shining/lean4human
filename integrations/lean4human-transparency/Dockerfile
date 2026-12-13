FROM node:24-alpine
WORKDIR /app
COPY transparency/*.ts transparency/
COPY integrations/lean4human-transparency/*.ts integrations/lean4human-transparency/
ENV LOG_DIR=/data PORT=8080
USER 65532:65532
EXPOSE 8080
CMD ["node", "integrations/lean4human-transparency/main.ts"]
