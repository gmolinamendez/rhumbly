class JsonHandler {
  handle(value) {
    return JSON.stringify(value);
  }
}

class TextHandler {
  handle(value) {
    return String(value);
  }
}

export function handleJson(value) {
  const handler = new JsonHandler();
  return handler.handle(value);
}

export function handleText(value) {
  const handler = new TextHandler();
  return handler.handle(value);
}
