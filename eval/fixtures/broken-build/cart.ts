import { missingHelper } from "./missing-module";

export function cartTotal(prices: number[]): number {
  return prices.reduce((sum, price) => sum + price, 0);
}

export function summarize(prices: number[]): string {
  return `total=${cartTotal(prices)} ${missingHelper()}`;
}

const unfinished: number = ;
