import { useEffect, useRef, useState } from "react";
import jsQR from "jsqr";
import type { Strings } from "../i18n/strings";

interface QrScannerProps {
  active: boolean;
  strings: Strings;
  onDetected: (value: string) => void;
}

export function QrScanner({ active, strings, onDetected }: QrScannerProps) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [status, setStatus] = useState<"opening" | "ready" | "error">("opening");
  const onDetectedRef = useRef(onDetected);
  onDetectedRef.current = onDetected;

  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    let stream: MediaStream | null = null;
    let rafId = 0;

    const start = async () => {
      setStatus("opening");
      if (!navigator.mediaDevices?.getUserMedia) {
        setStatus("error");
        return;
      }
      try {
        stream = await navigator.mediaDevices.getUserMedia({
          video: {
            facingMode: { ideal: "environment" },
            width: { ideal: 1280 },
            height: { ideal: 720 },
          },
          audio: false,
        });
        if (cancelled) {
          stream.getTracks().forEach((t) => t.stop());
          return;
        }
        const video = videoRef.current;
        if (!video) return;
        video.srcObject = stream;
        await video.play();
        setStatus("ready");

        let lastTick = 0;
        const scan = (now: number) => {
          if (cancelled) return;
          const v = videoRef.current;
          const c = canvasRef.current;
          if (
            now - lastTick >= 120 &&
            v &&
            c &&
            v.readyState >= 2 &&
            v.videoWidth > 0 &&
            v.videoHeight > 0
          ) {
            lastTick = now;
            const scale = Math.min(1, 960 / Math.max(v.videoWidth, v.videoHeight));
            const w = Math.max(1, Math.round(v.videoWidth * scale));
            const h = Math.max(1, Math.round(v.videoHeight * scale));
            c.width = w;
            c.height = h;
            const ctx = c.getContext("2d", { willReadFrequently: true });
            if (ctx) {
              ctx.drawImage(v, 0, 0, w, h);
              const img = ctx.getImageData(0, 0, w, h);
              const code = jsQR(img.data, img.width, img.height, {
                inversionAttempts: "attemptBoth",
              });
              if (code?.data && code.data.trim()) {
                onDetectedRef.current(code.data.trim());
                return;
              }
            }
          }
          rafId = window.requestAnimationFrame(scan);
        };
        rafId = window.requestAnimationFrame(scan);
      } catch {
        if (!cancelled) setStatus("error");
      }
    };

    void start();
    return () => {
      cancelled = true;
      if (rafId) window.cancelAnimationFrame(rafId);
      if (stream) stream.getTracks().forEach((t) => t.stop());
    };
  }, [active]);

  if (!active) return null;

  return (
    <div className="qr-box">
      {status === "error" ? (
        <div className="qr-fallback">{strings.cameraFailed}</div>
      ) : (
        <>
          <video ref={videoRef} className="qr-video" playsInline muted autoPlay />
          <canvas ref={canvasRef} style={{ display: "none" }} />
          <div className="qr-frame" />
          <div className="qr-caption">
            {status === "opening" ? strings.cameraOpening : strings.cameraTip}
          </div>
        </>
      )}
    </div>
  );
}
