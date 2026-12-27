import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fileView, uploadRules } from "../test/fixtures";
import { StreamError } from "./stream";
import { acceptAttribute, precheck, setUploader, uploadFile, uploadMessage } from "./upload";
import { t } from "../test/messages";

class FakeRequest {
  static last: FakeRequest;
  method = "";
  url = "";
  headers: Record<string, string> = {};
  body: FormData | null = null;
  status = 0;
  responseText = "";
  upload: { onprogress: ((event: { lengthComputable: boolean; loaded: number; total: number }) => void) | null } = { onprogress: null };
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;

  constructor() {
    FakeRequest.last = this;
  }

  open(method: string, url: string): void {
    this.method = method;
    this.url = url;
  }

  setRequestHeader(name: string, value: string): void {
    this.headers[name] = value;
  }

  send(body: FormData): void {
    this.body = body;
  }

  answer(status: number, body: unknown): void {
    this.status = status;
    this.responseText = typeof body === "string" ? body : JSON.stringify(body);
    this.onload?.();
  }
}

const png = () => new File([new Uint8Array(10)], "photo.png", { type: "image/png" });

beforeEach(() => {
  vi.stubGlobal("XMLHttpRequest", FakeRequest);
});

afterEach(() => {
  vi.unstubAllGlobals();
  document.cookie = "XSRF-TOKEN=; expires=Thu, 01 Jan 1970 00:00:00 GMT";
});

describe("uploadFile", () => {
  it("posts the visibility, then the file, with the CSRF token, and resolves the stored file", async () => {
    document.cookie = "XSRF-TOKEN=tok%20en";
    const progress = vi.fn();
    const pending = uploadFile(uploadRules(), png(), { visibility: "private", onProgress: progress });
    const request = FakeRequest.last;
    expect(request).toMatchObject({ method: "POST", url: "/admin/media" });
    expect(request.headers).toEqual({ Accept: "application/json", "X-XSRF-TOKEN": "tok en" });
    expect([...(request.body?.keys() ?? [])]).toEqual(["visibility", "file"]);
    expect(request.body?.get("visibility")).toBe("private");
    expect((request.body?.get("file") as File).name).toBe("photo.png");

    request.upload.onprogress?.({ lengthComputable: true, loaded: 5, total: 10 });
    request.upload.onprogress?.({ lengthComputable: false, loaded: 0, total: 0 });
    expect(progress).toHaveBeenCalledTimes(1);
    expect(progress).toHaveBeenCalledWith(0.5);

    request.answer(201, { file: fileView() });
    await expect(pending).resolves.toEqual(fileView());
    expect(progress).toHaveBeenLastCalledWith(1);
  });

  it("sends no visibility part and no token when there are none, and tolerates missing progress callbacks", async () => {
    const pending = uploadFile(uploadRules(), png());
    const request = FakeRequest.last;
    expect([...(request.body?.keys() ?? [])]).toEqual(["file"]);
    expect(request.headers).toEqual({ Accept: "application/json" });
    request.upload.onprogress?.({ lengthComputable: true, loaded: 1, total: 2 });
    request.answer(201, { file: fileView() });
    await expect(pending).resolves.toMatchObject({ id: fileView().id });
  });

  it("asks for the visibility its form's rules name", () => {
    void uploadFile(uploadRules({ url: "/admin/account/card/files", visibility: "private" }), png());
    expect(FakeRequest.last.url).toBe("/admin/account/card/files");
    expect(FakeRequest.last.body?.get("visibility")).toBe("private");
  });

  it("rejects with the message and field errors of a 422", async () => {
    const pending = uploadFile(uploadRules(), png());
    FakeRequest.last.answer(422, { error: { code: "invalid", message: "The file was refused.", fields: { file: ["Not a PNG."] } } });
    const error = await pending.catch((failure: unknown) => failure);
    expect(error).toBeInstanceOf(StreamError);
    expect(error).toMatchObject({ message: "The file was refused.", status: 422, fields: { file: ["Not a PNG."] } });
    expect(uploadMessage(error)).toBe("Not a PNG.");
  });

  it("rejects a 403 with its message, and a body that is not JSON with the status", async () => {
    const forbidden = uploadFile(uploadRules(), png());
    FakeRequest.last.answer(403, { error: { code: "forbidden", message: "You may not upload." } });
    await expect(forbidden).rejects.toMatchObject({ status: 403, message: "You may not upload.", fields: {} });

    const odd = uploadFile(uploadRules(), png());
    FakeRequest.last.answer(413, "<html>too big</html>");
    await expect(odd).rejects.toMatchObject({ status: 413, message: "The server answered 413." });

    const wrong = uploadFile(uploadRules(), png());
    FakeRequest.last.answer(201, { nothing: true });
    await expect(wrong).rejects.toMatchObject({ message: "The server answered 201." });
  });

  /** Forty-sixth review AM5. */
  it("is sent once more, with the new token, when it is refused for its token alone", async () => {
    document.cookie = "XSRF-TOKEN=old";
    const pending = uploadFile(uploadRules(), png());
    const first = FakeRequest.last;
    const refusal = { error: { code: "csrf", message: "Send it again." } };
    document.cookie = "XSRF-TOKEN=fresh";
    first.answer(403, refusal);
    await vi.waitFor(() => {
      expect(FakeRequest.last).not.toBe(first);
    });
    const second = FakeRequest.last;
    expect([first.headers["X-XSRF-TOKEN"], second.headers["X-XSRF-TOKEN"]]).toEqual(["old", "fresh"]);
    expect((second.body?.get("file") as File).name).toBe("photo.png");
    // A second refusal is shown.
    second.answer(403, refusal);
    await expect(pending).rejects.toMatchObject({ status: 403, message: "Send it again." });
    expect(FakeRequest.last).toBe(second);
  });

  it("tells a signed-out user to log in again", async () => {
    const pending = uploadFile(uploadRules(), png());
    FakeRequest.last.answer(401, "");
    await expect(pending).rejects.toMatchObject({ status: 401, message: expect.stringContaining("session has ended") as unknown });
  });

  it("rejects when the network fails", async () => {
    const pending = uploadFile(uploadRules(), png());
    FakeRequest.last.onerror?.();
    await expect(pending).rejects.toMatchObject({ status: 0, message: expect.stringContaining("could not be sent") as unknown });
  });
});

describe("setUploader", () => {
  it("has files go elsewhere, and back to the site", async () => {
    const elsewhere = vi.fn(() => Promise.resolve(fileView()));
    setUploader(elsewhere);
    const file = new File(["x"], "a.png");
    const rules = uploadRules();
    await uploadFile(rules, file);
    expect(elsewhere).toHaveBeenCalledExactlyOnceWith(rules, file, {});
    setUploader();
    void uploadFile(rules, file);
    expect(FakeRequest.last.url).toBe(rules.url);
    expect(elsewhere).toHaveBeenCalledOnce();
  });
});

describe("precheck", () => {
  it("accepts a file of an accepted extension within the limit, whatever the case", () => {
    expect(precheck(new File([""], "A.PNG"), uploadRules(), t)).toBeNull();
    expect(precheck(new File([""], "a.png"), uploadRules({ extensions: [".png"] }), t)).toBeNull();
  });

  it("refuses a file that is too large, or of another kind", () => {
    expect(precheck(new File([new Uint8Array(20)], "a.png"), uploadRules({ max_bytes: 10 }), t)).toBe(
      "This file is 20 bytes; the site accepts files up to 10 bytes.",
    );
    expect(precheck(new File([""], "a.exe"), uploadRules(), t)).toContain("Accepted: png, jpg, pdf.");
    expect(precheck(new File([""], "noextension"), uploadRules(), t)).toContain("not accepted");
  });

  it("checks no extension when the site lists none", () => {
    expect(precheck(new File([""], "a.anything"), uploadRules({ extensions: [] }), t)).toBeNull();
  });
});

describe("acceptAttribute and uploadMessage", () => {
  it("lists extensions with a dot, or nothing", () => {
    expect(acceptAttribute(uploadRules())).toBe(".png,.jpg,.pdf");
    expect(acceptAttribute(uploadRules({ extensions: [".png"] }))).toBe(".png");
    expect(acceptAttribute(uploadRules({ extensions: [] }))).toBeUndefined();
  });

  it("falls back to the error's message, then to a generic one", () => {
    expect(uploadMessage(new StreamError("Try again shortly.", 409))).toBe("Try again shortly.");
    expect(uploadMessage(new Error("boom"))).toBe("The upload failed.");
  });
});
