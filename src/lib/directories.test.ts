import { describe,expect,it } from "vitest";
import { mapped,oscDirectory } from "./directories";
import { changes } from "./changes";

describe("session directory mapping",()=>{
  it("reads OSC 7 and matches only complete prefixes",()=>{
    expect(oscDirectory("file://example.com/volume1/a%20b")).toBe("/volume1/a b");
    expect(mapped("/volume1/a b","/volume1/","/")).toBe("/a b");
    expect(mapped("/a b","/","/volume1/")).toBe("/volume1/a b");
    expect(mapped("/volume11","/volume1","/")).toBeUndefined();
    expect(mapped("/volume1","/volume1","/")).toBe("/");
  });
  it("rejects terminal control sequences and relative roots",()=>{
    expect(oscDirectory("file://host/a%0Db")).toBeUndefined();
    expect(oscDirectory("https://host/foo")).toBeUndefined();
    expect(oscDirectory("file:///bad%ff")).toBeUndefined();
    expect(mapped("/tmp/../other","/tmp","/")).toBeUndefined();
    expect(mapped("/tmp","/tmp","bad")).toBeUndefined();
  });
});

it("shows only changed lines and caps the diff preview",()=>{
  expect(changes("a\nb\nc","a\nx\nb\nc")).toEqual(["+ 2  x"]);
  expect(changes("a\nb\nc","a\nc")).toEqual(["− 2  b"]);
  expect(changes("a","a")).toEqual([]);
  expect(changes("a\n".repeat(5000),"b").at(-1)).toBe("…");
});
