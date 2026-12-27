const ORDERS_URL = "http://orders-service:8080";

export async function fetchOrder(id: string): Promise<unknown> {
  const response = await fetch(`${ORDERS_URL}/orders/${id}`);
  return response.json();
}

export async function invoiceFor(id: string): Promise<string> {
  const order = await fetchOrder(id);
  return `invoice for ${JSON.stringify(order)}`;
}
