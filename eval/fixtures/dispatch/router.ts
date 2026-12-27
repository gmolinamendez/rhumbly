class ApiRouter {
  route(path: string): string {
    return `api:${path}`;
  }
}

class StaticRouter {
  route(path: string): string {
    return `static:${path}`;
  }
}

export function routeApi(router: ApiRouter, path: string): string {
  return router.route(path);
}

export function routeStatic(router: StaticRouter, path: string): string {
  return router.route(path);
}
