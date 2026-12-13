// Run with Node 24, or Node 22.12+ and --experimental-strip-types.
import assert from "node:assert/strict";
import { narration } from "../ui/src/narration.ts";

const markdown = [
  "# Update", "1. Use [this guide](https://example.invalid/path(test)) by 2026-12-12.",
  "2. Spend $25 for 8 GB. Finish 20% faster.", "Trace 1234567890123456",
  "~~~js", "hidden();", "~~~", "Visit https://example.invalid",
  "| Name | Time |", "|---|---|", "| Start | 35 ms |", "All done."
].join("\n");
const text = narration(markdown).join(" ");
assert.match(text, /Update\. Use this guide by December 12, 2026\./);
assert.match(text, /25 dollars for 8 gigabytes\. Finish 20 percent faster/);
assert.match(text, /Name, Time\. Start, 35 milliseconds\. All done\.$/);
assert.doesNotMatch(text, /invalid|hidden|12345678|~~~|\|/);
assert.deepEqual(narration("https://example.invalid\n1234567890\n~~~txt\nunfinished"), []);
assert.match(narration("10% en 30 ms", true)[0], /10 por ciento en 30 milisegundos/);
assert.deepEqual(narration("Open [the board](vectocode://review/item)."), ["Open the board."]);
assert.deepEqual(narration("vectocode://message/hidden-id"), []);
const prose = Array.from({length:150}, (_,i) => "Line "+i+" remains in order.").join(" ");
const pieces = narration(prose);
assert.equal(pieces.join(" "),prose);
assert.ok(pieces.length>2 && pieces[0].length<=70);
assert.ok(pieces.every(p=>p.length && Array.from(p).length<=220));
assert.equal(narration("語".repeat(400)).join(""), "語".repeat(400));
console.log("PASS • speech normalization, links, code, numbers, units, dates, tables and long replies");
