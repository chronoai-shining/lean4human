FROM node:24-alpine AS build
WORKDIR /app/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY locales.json /app/locales.json
COPY web/ ./
ARG SOURCE_REPOSITORY
RUN npm run build

FROM nginxinc/nginx-unprivileged:stable-alpine
COPY web/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=build /app/web/dist/ /usr/share/nginx/html/
USER 101:101
EXPOSE 8080
# The chrono-cd Service selects a ready pod on each new connection. No peer
# lookup in standalone Docker, or in a cluster with a different service name.
ENTRYPOINT ["sh", "-ec", "\
  case \"$HOSTNAME\" in lean4human-web-*) \
    if [ -n \"$KUBERNETES_SERVICE_HOST\" ]; then \
      mkdir -p /tmp/rollout; \
      printf 'server lean4human-web:8080 max_fails=0; # %s\\n' 1 2 3 4 > /tmp/rollout/service.conf; \
    fi ;; \
  esac; \
  exec nginx -g 'daemon off;'"]
