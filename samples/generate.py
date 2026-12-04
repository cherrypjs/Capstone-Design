#!/usr/bin/env python3
"""샘플 데이터 생성기 (실데이터 아님: 장비명·LOT·값 모두 가상).

만드는 것
  samples/share/cases/YYYY/MM/<ULID>.json   샘플 케이스 (공유폴더 구조 그대로)
  samples/share/config/patterns.toml        기본 패턴 설정 사본
  samples/logs/*.log                        검색 테스트용 새 로그 (같은 고장, 다른 시각·LOT·값)
  samples/golden.toml                       검색 정답 세트 ("이 로그면 이 케이스가 상위 5위")
  samples/history.csv                       기존 조치이력 가져오기 예시 (CP949, 엑셀 저장 형식)

같은 입력이면 항상 같은 결과 (ULID 도 고정). 실행: python3 samples/generate.py
"""
import hashlib
import json
import os
import shutil
from datetime import datetime, timedelta, timezone

ROOT = os.path.dirname(os.path.abspath(__file__))
KST = timezone(timedelta(hours=9))
CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"


def ulid(ts: datetime, key: str) -> str:
    ms = int(ts.timestamp() * 1000)
    rand = int.from_bytes(hashlib.sha256(key.encode()).digest()[:10], "big")
    n = (ms << 80) | rand
    out = []
    for _ in range(26):
        out.append(CROCKFORD[n & 31])
        n >>= 5
    return "".join(reversed(out))


def t(s: str) -> datetime:
    return datetime.strptime(s, "%Y-%m-%d %H:%M").replace(tzinfo=KST)


def log(start: str, lines, lot=None):
    """lines: [(초 간격, 레벨, 메시지)] → 시각이 붙은 로그"""
    base = datetime.strptime(start, "%Y-%m-%d %H:%M:%S")
    out = []
    for i, (dt, lvl, msg) in enumerate(lines):
        base += timedelta(seconds=dt, milliseconds=(i * 137) % 1000)
        m = msg.replace("{LOT}", lot or "")
        out.append(f"{base:%Y-%m-%d %H:%M:%S}.{(i * 137) % 1000:03d} [{lvl}] {m}")
    return "\n".join(out)


# ─────────────────────────────────────────────────────────────
# 샘플 케이스 정의: key 는 정답 세트에서 참조하는 이름
# ─────────────────────────────────────────────────────────────
CASES = []


def case(key, when, author, model, unit, process, codes, symptom, raw_log, cause, action,
         parts=(), downtime=None, status="resolved", tags=()):
    CASES.append(dict(key=key, when=when, author=author, model=model, unit=unit, process=process,
                      codes=list(codes), symptom=symptom, raw_log=raw_log, cause=cause, action=action,
                      parts=list(parts), downtime=downtime, status=status, tags=list(tags)))


# ── Wire Bonder WB-A100 (E1xxx) ──
case("wb_e1023_capillary", "2026-03-11 09:20", "김민수", "WB-A100", "3호기", "Wire Bond", ["E1023"],
     "본딩 후 Bond force 알람 연속 발생, 볼 찌그러짐",
     log("2026-03-11 09:02:11", [
         (0, "INF", "Lot start LOT {LOT} recipe=RCP-018"),
         (31, "INF", "Bond cycle 1520 ok"),
         (12, "ERR", "E1023 Bond force over limit: 151.8g (limit 140.0g) unit=3"),
         (1, "INF", "Bond head stop"),
         (40, "ERR", "E1023 Bond force over limit: 149.2g (limit 140.0g) unit=3"),
         (2, "WRN", "Capillary touch count 1,482,300 exceeds 1,400,000"),
     ], "AB12345"),
     "Capillary 수명 초과로 팁 마모 → 볼 형성 불량",
     "Capillary 교체 후 Bond force 캘리브레이션 실시. 이후 300 cycle 이상 없음",
     parts=["Capillary"], downtime=45, tags=["본딩", "소모품"])

case("wb_e1023_usg", "2026-06-02 14:05", "이수진", "WB-A100", "5호기", "Wire Bond", ["E1023"],
     "Bond force 초과 알람, Capillary 교체해도 재발",
     log("2026-06-02 13:40:05", [
         (0, "INF", "Lot start LOT {LOT} recipe=RCP-018"),
         (20, "ERR", "E1023 Bond force over limit: 146.0g (limit 140.0g) unit=5"),
         (3, "WRN", "USG output current low: 62mA (min 80mA)"),
         (2, "WRN", "USG impedance out of range: 18.4ohm"),
         (15, "INF", "Bond head stop"),
     ], "CD20817"),
     "트랜스듀서(USG) 출력 저하로 접합 에너지 부족 → 압력 보상하며 Bond force 초과",
     "USG 트랜스듀서 체결 토크 재조정, USG 캘리브레이션. 임피던스 정상(9.8ohm) 복귀",
     parts=[], downtime=90, tags=["본딩", "USG"])

case("wb_e1107_wirefeed", "2026-04-18 22:40", "박지훈", "WB-A100", "1호기", "Wire Bond", ["E1107"],
     "와이어 피드 에러, 테일 짧음",
     log("2026-04-18 22:31:50", [
         (0, "ERR", "E1107 Wire feed error: tail length short 0.21mm (min 0.30mm)"),
         (5, "WRN", "Wire clamp open time 3.1ms"),
         (8, "ERR", "E1107 Wire feed error: tail length short 0.19mm (min 0.30mm)"),
         (2, "INF", "Auto retry 3/3 failed, machine stop"),
     ]),
     "와이어 클램프 오염으로 와이어 미끄러짐",
     "와이어 클램프 IPA 청소, 와이어 스풀 텐션 재조정",
     downtime=25, tags=["와이어"])

case("wb_e1210_nsop", "2026-07-21 10:15", "최동현", "WB-A100", "3호기", "Wire Bond", ["E1210"],
     "NSOP (패드 미접합) 알람 다발",
     log("2026-07-21 09:58:30", [
         (0, "INF", "Lot start LOT {LOT}"),
         (44, "ERR", "E1210 NSOP detected at bond 2 die 14"),
         (9, "ERR", "E1210 NSOP detected at bond 2 die 15"),
         (1, "WRN", "Heat block temperature 182.4C (set 220.0C)"),
         (1, "INF", "Machine stop by NSOP count 3"),
     ], "EF33018"),
     "히트블록 히터 카트리지 단선으로 온도 저하",
     "히터 카트리지 교체 후 온도 220℃ 안정화 확인, 샘플 본딩 풀테스트 OK",
     parts=["Heater cartridge"], downtime=120, tags=["온도"])

case("wb_e1311_nsol", "2025-11-03 16:20", "김민수", "WB-A100", "2호기", "Wire Bond", ["E1311"],
     "NSOL (리드 미접합) 발생",
     log("2025-11-03 16:01:12", [
         (0, "ERR", "E1311 NSOL detected at bond 1 lead 22"),
         (3, "WRN", "Window clamp pressure low: 0.18MPa"),
         (30, "ERR", "E1311 NSOL detected at bond 1 lead 23"),
     ]),
     "윈도우 클램프 마모로 리드프레임 들뜸",
     "윈도우 클램프 교체, 클램프 압력 0.30MPa 재설정",
     parts=["Window clamp"], downtime=60)

case("wb_e1502_pr", "2026-09-09 08:30", "이수진", "WB-A100", "4호기", "Wire Bond", ["E1502"],
     "PR 인식 실패로 자주 멈춤",
     log("2026-09-09 08:10:00", [
         (0, "ERR", "E1502 PR fail: reference not found score 412 (min 700)"),
         (6, "ERR", "E1502 PR fail: reference not found score 388 (min 700)"),
         (2, "WRN", "Lighting level coaxial 85 ring 40"),
     ]),
     "카메라 렌즈 오염 + 조명 밝기 변화",
     "렌즈 청소, 조명 재설정 후 PR 티칭 다시 실시",
     downtime=20, tags=["비전"])

case("wb_e1044_efo", "2026-02-14 19:45", "박지훈", "WB-A100", "3호기", "Wire Bond", ["E1044"],
     "EFO 에러, 볼이 안 만들어짐",
     log("2026-02-14 19:30:20", [
         (0, "ERR", "E1044 EFO open: no spark current"),
         (2, "ERR", "E1044 EFO open: no spark current"),
         (1, "INF", "Free air ball not formed, stop"),
     ]),
     "EFO 전극(wand) 끝단 마모·오염",
     "EFO wand 교체, 갭 0.5mm 재설정",
     parts=["EFO wand"], downtime=35)

case("wb_e1650_servo", "2026-10-02 03:10", "최동현", "WB-A100", "6호기", "Wire Bond", ["E1650"],
     "XY 테이블 서보 알람으로 설비 정지",
     log("2026-10-02 02:55:41", [
         (0, "ERR", "E1650 XY table servo alarm axis=X code=AL.16"),
         (1, "WRN", "Encoder count error X: 0x1F3A"),
         (60, "INF", "Servo reset ok"),
         (130, "ERR", "E1650 XY table servo alarm axis=X code=AL.16"),
     ]),
     "X축 엔코더 케이블 커넥터 접촉 불량",
     "엔코더 케이블 재체결 및 커넥터 고정, 서보 앰프 리셋",
     downtime=50, status="workaround", tags=["서보", "재발주의"])

# ── Die Attacher DA-200 (ALM-xxx) ──
case("da_alm102_collet", "2026-05-12 11:00", "이수진", "DA-200", "1호기", "Die Attach", ["ALM-102"],
     "픽업 진공 저하 알람, 다이 떨어뜨림",
     log("2026-05-12 10:44:03", [
         (0, "INF", "Wafer load WF {LOT} map ok"),
         (19, "ERR", "ALM-102 Pick-up vacuum low: -32.5kPa (min -60.0kPa) collet #2"),
         (2, "WRN", "Die drop detected after pick"),
         (10, "ERR", "ALM-102 Pick-up vacuum low: -30.1kPa (min -60.0kPa) collet #2"),
     ], "W2345-07"),
     "콜렛 흡착홀 막힘 (에폭시 잔여물)",
     "콜렛 교체, 흡착 라인 에어 블로우",
     parts=["Collet"], downtime=30, tags=["진공"])

case("da_alm102_filter", "2026-08-25 15:30", "박지훈", "DA-200", "2호기", "Die Attach", ["ALM-102"],
     "진공 저하 알람, 콜렛 바꿔도 동일",
     log("2026-08-25 15:12:44", [
         (0, "ERR", "ALM-102 Pick-up vacuum low: -41.0kPa (min -60.0kPa) collet #1"),
         (4, "WRN", "Vacuum ejector supply pressure low: 0.38MPa (min 0.45MPa)"),
         (2, "WRN", "Vacuum filter differential pressure high"),
         (8, "ERR", "ALM-102 Pick-up vacuum low: -39.6kPa (min -60.0kPa) collet #2"),
     ]),
     "진공 이젝터 필터 막힘으로 공급 압력 저하",
     "진공 필터 교체, 공급 압력 0.50MPa 확인",
     parts=["Vacuum filter"], downtime=40, tags=["진공"])

case("da_alm215_map", "2026-01-20 13:10", "김민수", "DA-200", "1호기", "Die Attach", ["ALM-215"],
     "웨이퍼 맵 불일치로 다이를 못 찾음",
     log("2026-01-20 13:01:10", [
         (0, "ERR", r"ALM-215 Wafer map load fail: \\MAPSRV\maps\W1188-03.map not found"),
         (3, "ERR", "ALM-215 Die not found at map origin (row 0 col 0)"),
     ]),
     "MES 맵 서버 경로 변경 후 설비 경로 미반영",
     "맵 서버 경로 파라미터 수정, 맵 재다운로드",
     downtime=15, tags=["MES", "맵"])

case("da_alm230_ejector", "2025-09-17 07:50", "최동현", "DA-200", "3호기", "Die Attach", ["ALM-230"],
     "이젝터 핀 높이 에러, 다이 크랙",
     log("2025-09-17 07:33:20", [
         (0, "ERR", "ALM-230 Ejector pin height error: 0.412mm (set 0.300mm)"),
         (2, "WRN", "Die crack detected by post-bond inspection"),
     ]),
     "이젝터 핀 끝 마모로 높이 편차",
     "이젝터 핀 4ea 교체, 핀 높이 0.30mm 재설정",
     parts=["Ejector pin"], downtime=55)

case("da_alm318_epoxy", "2026-04-02 10:40", "이수진", "DA-200", "2호기", "Die Attach", ["ALM-318"],
     "에폭시 도포량 부족 알람",
     log("2026-04-02 10:25:00", [
         (0, "ERR", "ALM-318 Epoxy dispense volume low: 0.62mg (min 0.80mg)"),
         (5, "WRN", "Syringe pressure 0.21MPa"),
         (9, "ERR", "ALM-318 Epoxy dispense volume low: 0.58mg (min 0.80mg)"),
     ]),
     "디스펜서 노즐 부분 경화로 막힘",
     "노즐 교체, 에폭시 시린지 신품 교체, 도포량 0.9mg 확인",
     parts=["Nozzle", "Epoxy syringe"], downtime=35, tags=["에폭시"])

case("da_alm402_zaxis", "2026-11-14 18:20", "박지훈", "DA-200", "1호기", "Die Attach", ["ALM-402"],
     "본드헤드 Z축 과부하",
     log("2026-11-14 18:05:30", [
         (0, "ERR", "ALM-402 Bond head Z axis overload: torque 128% (limit 110%)"),
         (40, "ERR", "ALM-402 Bond head Z axis overload: torque 131% (limit 110%)"),
     ]),
     "Z축 LM 가이드 윤활 부족",
     "Z축 가이드 청소 및 그리스 도포, 토크 85% 확인",
     downtime=70, tags=["윤활"])

case("da_alm511_theta", "2026-10-28 09:05", "김민수", "DA-200", "3호기", "Die Attach", ["ALM-511"],
     "웨이퍼 테이블 세타 정렬 실패",
     log("2026-10-28 08:50:00", [
         (0, "ERR", "ALM-511 Wafer table theta align fail: 0.82deg (max 0.50deg)"),
         (2, "INF", "Retry align 2/2 fail"),
     ]),
     "웨이퍼 링 프레임 변형",
     "링 프레임 교체 후 재정렬. 동일 LOT 프레임 전수 점검 요청",
     downtime=20, status="workaround")

# ── Dicing Saw SAW-3 (ERR-xx) ──
case("saw_err52_blade", "2026-06-30 23:15", "최동현", "SAW-3", "2호기", "Saw", ["ERR-52"],
     "블레이드 파손 감지로 정지",
     log("2026-06-30 22:58:10", [
         (0, "INF", "Cut start ch1 index 2.510mm LOT {LOT}"),
         (300, "ERR", "ERR-52 Blade breakage detected (BBD) Z1"),
         (1, "WRN", "Blade exposure 0.62mm, cut count 18,220"),
         (1, "INF", "Spindle Z1 stop"),
     ], "GH55120"),
     "블레이드 수명 초과 + 노출량 과다",
     "블레이드 교체, 블레이드 높이 셋업(BHS), 드레싱 후 커프 확인",
     parts=["Blade"], downtime=40, tags=["블레이드", "소모품"])

case("saw_err61_water", "2026-03-27 06:40", "이수진", "SAW-3", "1호기", "Saw", ["ERR-61"],
     "절삭수 유량 저하 알람",
     log("2026-03-27 06:30:00", [
         (0, "ERR", "ERR-61 Cutting water flow low: 0.8L/min (min 1.5L/min)"),
         (10, "WRN", "Spindle cooling water temp 27.5C"),
         (20, "ERR", "ERR-61 Cutting water flow low: 0.7L/min (min 1.5L/min)"),
     ]),
     "절삭수 필터 막힘",
     "절삭수 라인 필터 교체, 유량 2.0L/min 확인",
     parts=["Water filter"], downtime=25, tags=["냉각수"])

case("saw_err17_spindle", "2025-12-08 14:00", "박지훈", "SAW-3", "2호기", "Saw", ["ERR-17"],
     "스핀들 전류 과다, 이상음",
     log("2025-12-08 13:45:21", [
         (0, "WRN", "Spindle Z2 current 4.8A (normal 3.2A)"),
         (30, "ERR", "ERR-17 Spindle overload Z2"),
         (1, "INF", "Spindle Z2 stop"),
     ]),
     "스핀들 베어링 손상 (에어 베어링 오염)",
     "스핀들 Z2 교체 (예비품), 고장 스핀들 메이커 수리 의뢰",
     parts=["Spindle"], downtime=240, tags=["스핀들", "고비용"])

case("saw_err33_kerf", "2026-09-15 11:25", "김민수", "SAW-3", "1호기", "Saw", ["ERR-33"],
     "커프 체크 NG, 칩핑 증가",
     log("2026-09-15 11:10:40", [
         (0, "ERR", "ERR-33 Kerf check NG: chipping 28um (max 20um) ch2"),
         (2, "WRN", "Kerf width 38um (target 32um)"),
     ]),
     "블레이드 날 무뎌짐 (글레이징)",
     "드레싱 보드로 블레이드 드레싱, 이송속도 10% 감속",
     downtime=15, tags=["블레이드"])

case("saw_err45_chuck", "2026-07-07 16:50", "최동현", "SAW-3", "3호기", "Saw", ["ERR-45"],
     "척 테이블 진공 저하",
     log("2026-07-07 16:40:30", [
         (0, "ERR", "ERR-45 Chuck table vacuum low: -55kPa (min -75kPa)"),
         (3, "INF", "Wafer unload aborted"),
     ]),
     "척 테이블 다공판(포러스) 실리콘 슬러지 막힘",
     "척 테이블 세정, 포러스 플레이트 역세척",
     downtime=30, tags=["진공"])

# ── Mold MD-50 (E2xxx) ──
case("md_e2001_temp", "2026-05-29 12:30", "박지훈", "MD-50", "1호기", "Mold", ["E2001"],
     "금형 온도 범위 이탈",
     log("2026-05-29 12:10:00", [
         (0, "ERR", "E2001 Mold temperature out of range: lower die 162.0C (175.0+-5.0)"),
         (1, "WRN", "Thermocouple TC-4 reading unstable"),
         (60, "ERR", "E2001 Mold temperature out of range: lower die 158.4C (175.0+-5.0)"),
     ]),
     "하부 금형 열전대(TC-4) 단선",
     "열전대 TC-4 교체, 온도 안정화 30분 대기 후 생산",
     parts=["Thermocouple"], downtime=80, tags=["온도"])

case("md_e2014_pressure", "2026-08-11 21:00", "김민수", "MD-50", "2호기", "Mold", ["E2014"],
     "트랜스퍼 압력 부족, 미충진",
     log("2026-08-11 20:48:55", [
         (0, "ERR", "E2014 Transfer pressure low: 6.1MPa (min 7.5MPa) plunger 3"),
         (2, "WRN", "Incomplete fill detected cavity 3"),
     ]),
     "플런저 팁 마모로 압력 누설",
     "플런저 팁 교체, 압력 8.0MPa 확인",
     parts=["Plunger tip"], downtime=65)

case("md_e2030_eject", "2025-10-21 08:15", "이수진", "MD-50", "1호기", "Mold", ["E2030"],
     "컬 이젝트 실패",
     log("2025-10-21 08:01:30", [
         (0, "ERR", "E2030 Cull eject fail: ejector pin not returned"),
         (5, "INF", "Press open interlock"),
     ]),
     "이젝터 핀 고착 (EMC 버 누적)",
     "이젝터 핀 분해 청소, 이형제 도포",
     downtime=45)

# ── Test Handler TH-8 (ALM-7xx) ──
case("th_alm710_jam", "2026-02-03 05:20", "최동현", "TH-8", "1호기", "Test", ["ALM-710"],
     "인풋 셔틀 자재 걸림 반복",
     log("2026-02-03 05:05:10", [
         (0, "ERR", "ALM-710 Jam at input shuttle sensor S12"),
         (30, "ERR", "ALM-710 Jam at input shuttle sensor S12"),
     ]),
     "셔틀 감지 센서 S12 렌즈 오염",
     "센서 S12 청소 및 감도 재조정",
     downtime=10, tags=["센서"])

case("th_alm722_socket", "2026-11-25 13:45", "박지훈", "TH-8", "2호기", "Test", ["ALM-722"],
     "소켓 접촉 불량으로 오픈/쇼트 불량 증가",
     log("2026-11-25 13:30:00", [
         (0, "ERR", "ALM-722 Socket contact fail site 3: open/short NG 14/100"),
         (5, "WRN", "Contact resistance 2.8ohm (max 1.0ohm) site 3"),
     ]),
     "포고핀 끝 오염·마모",
     "소켓 site 3 포고핀 교체, 소켓 클리닝 시트 3회",
     parts=["Pogo pin"], downtime=30, tags=["소켓"])

case("th_alm735_soak", "2026-06-16 02:30", "김민수", "TH-8", "1호기", "Test", ["ALM-735"],
     "소크 챔버 온도 초과",
     log("2026-06-16 02:12:00", [
         (0, "ERR", "ALM-735 Soak chamber over temperature: 131.2C (set 125.0C)"),
         (1, "WRN", "Heater SSR output stuck on"),
     ]),
     "히터 SSR 단락 고장",
     "SSR 교체, 온도 컨트롤러 오토튜닝",
     parts=["SSR"], downtime=95, tags=["온도"])

case("th_alm760_comm", "2026-09-30 17:10", "이수진", "TH-8", "3호기", "Test", ["ALM-760"],
     "테스터 통신 타임아웃",
     log("2026-09-30 17:00:05", [
         (0, "ERR", "ALM-760 Tester communication timeout (GPIB) 5000ms"),
         (20, "ERR", "ALM-760 Tester communication timeout (GPIB) 5000ms"),
         (2, "INF", "Lot hold"),
     ]),
     "GPIB 케이블 커넥터 반쯤 빠짐",
     "GPIB 케이블 재체결 및 고정, 테스터 재시작",
     downtime=20, tags=["통신"])

# ── 코드 없는 케이스 (사람이 쓴 증상만) ──
case("wb_nocode_ballsize", "2026-04-28 10:00", "김민수", "WB-A100", "2호기", "Wire Bond", [],
     "본딩 후 볼 사이즈 불균일, 알람은 없음", "",
     "EFO 전류 설정이 레시피 변경 때 초기값으로 돌아감",
     "EFO 전류 레시피 값 복구, 볼 사이즈 샘플 측정 OK", downtime=30, tags=["레시피"])

case("da_nocode_vacsensor", "2026-10-10 14:20", "박지훈", "DA-200", "2호기", "Die Attach", [],
     "진공 센서 이상, 값이 튐", "",
     "진공 센서 케이블 피복 손상으로 노이즈",
     "진공 센서 케이블 교체 및 배선 경로 변경", parts=["Sensor cable"], downtime=40, tags=["진공", "센서"])

case("da_nocode_epoxybleed", "2026-03-05 09:40", "이수진", "DA-200", "3호기", "Die Attach", [],
     "에폭시 번짐 (블리드) 불량", "",
     "큐어 전 대기 시간 과다 (라인 정체)",
     "도포 후 큐어 대기 30분 이내로 운영 규칙 변경", downtime=0, status="workaround", tags=["에폭시", "공정"])

case("saw_nocode_noise", "2026-11-02 22:10", "최동현", "SAW-3", "3호기", "Saw", [],
     "모터 이상음, 진동 큼", "",
     "X축 볼스크류 윤활 부족",
     "볼스크류 그리스 주입, 진동 측정 정상", downtime=35, tags=["윤활"])

case("md_open_void", "2026-11-28 15:00", "박지훈", "MD-50", "2호기", "Mold", ["E2102"],
     "보이드 불량 간헐 발생, 원인 조사 중",
     log("2026-11-28 14:40:00", [
         (0, "WRN", "E2102 Void detected by X-ray inline cavity 2"),
         (600, "WRN", "E2102 Void detected by X-ray inline cavity 2"),
     ]),
     "", "EMC 보관 온도 기록 확인 중, 진공 벤트 청소 1차 실시", downtime=0, status="open", tags=["조사중"])

case("wb_old_e1023", "2023-05-10 11:00", "최동현", "WB-A100", "3호기", "Wire Bond", ["E1023"],
     "Bond force 초과",
     log("2023-05-10 10:45:00", [
         (0, "ERR", "E1023 Bond force over limit: 145.1g (limit 140.0g)"),
     ]),
     "Capillary 마모", "Capillary 교체", parts=["Capillary"], downtime=40)


# ─────────────────────────────────────────────────────────────
# 정답 세트: 새로 발생한 것처럼 시각·LOT·값을 바꾼 로그, 사람이 친 검색어
# ─────────────────────────────────────────────────────────────
GOLDEN = [
    # (이름, 쿼리 또는 None, 로그파일명 또는 None, 로그내용, 기종, 정답 key 목록)
    ("WB E1023 재발 로그 (시각·LOT·값 다름)", None, "wb_e1023_new.log",
     log("2026-12-04 13:01:40", [
         (0, "INF", "Lot start LOT {LOT} recipe=RCP-018"),
         (31, "ERR", "E1023 Bond force over limit: 152.3g (limit 140.0g) unit=3"),
         (1, "INF", "Bond head stop"),
         (2, "WRN", "Capillary touch count 1,511,020 exceeds 1,400,000"),
     ], "AB99881"), "WB-A100", ["wb_e1023_capillary"]),
    ("WB E1023 + USG 경고 → USG 케이스가 위", None, "wb_e1023_usg_new.log",
     log("2026-12-03 08:20:00", [
         (0, "ERR", "E1023 Bond force over limit: 147.7g (limit 140.0g) unit=5"),
         (2, "WRN", "USG output current low: 58mA (min 80mA)"),
         (1, "WRN", "USG impedance out of range: 21.0ohm"),
     ]), "", ["wb_e1023_usg"]),
    ("알람 문구만 (시각 없이 화면에서 복사)", "[ERR] E1107 Wire feed error: tail length short 0.18mm (min 0.30mm)", None, None, "",
     ["wb_e1107_wirefeed"]),
    ("코드만 입력", "E1650", None, None, "", ["wb_e1650_servo"]),
    ("NSOP 로그 일부", None, "wb_nsop.log",
     log("2026-12-01 11:00:00", [
         (0, "ERR", "E1210 NSOP detected at bond 2 die 3"),
         (3, "WRN", "Heat block temperature 190.2C (set 220.0C)"),
     ]), "", ["wb_e1210_nsop"]),
    ("DA 진공 저하 + 콜렛 표시", None, "da_vac_collet.log",
     log("2026-12-02 09:00:00", [
         (0, "ERR", "ALM-102 Pick-up vacuum low: -28.0kPa (min -60.0kPa) collet #1"),
         (3, "WRN", "Die drop detected after pick"),
     ]), "DA-200", ["da_alm102_collet"]),
    ("DA 진공 저하 + 공급 압력 경고 → 필터 케이스", None, "da_vac_filter.log",
     log("2026-12-02 10:00:00", [
         (0, "ERR", "ALM-102 Pick-up vacuum low: -44.0kPa (min -60.0kPa) collet #1"),
         (2, "WRN", "Vacuum ejector supply pressure low: 0.36MPa (min 0.45MPa)"),
         (1, "WRN", "Vacuum filter differential pressure high"),
     ]), "DA-200", ["da_alm102_filter"]),
    ("맵 로드 실패 (경로·웨이퍼 다름)", r"ALM-215 Wafer map load fail: \\MAPSRV\maps\W7777-11.map not found", None, None, "",
     ["da_alm215_map"]),
    ("이젝터 핀 높이", "Ejector pin height error 0.398mm", None, None, "", ["da_alm230_ejector"]),
    ("에폭시 도포량 부족 (한글)", "에폭시 도포량 부족", None, None, "", ["da_alm318_epoxy"]),
    ("블레이드 파손 (한글)", "블레이드 파손", None, None, "", ["saw_err52_blade"]),
    ("블레이드 파손 로그", None, "saw_bbd.log",
     log("2026-12-04 01:10:00", [
         (0, "INF", "Cut start ch1 index 2.510mm LOT {LOT}"),
         (250, "ERR", "ERR-52 Blade breakage detected (BBD) Z1"),
         (1, "INF", "Spindle Z1 stop"),
     ], "JK10293"), "SAW-3", ["saw_err52_blade"]),
    ("절삭수 유량 (영문 일부)", "Cutting water flow low", None, None, "", ["saw_err61_water"]),
    ("스핀들 과부하", "ERR-17 Spindle overload Z1", None, None, "", ["saw_err17_spindle"]),
    ("칩핑 (한글 2글자)", "칩핑", None, None, "", ["saw_err33_kerf"]),
    ("금형 온도 이탈 로그", None, "md_temp.log",
     log("2026-12-03 22:00:00", [
         (0, "ERR", "E2001 Mold temperature out of range: lower die 160.3C (175.0+-5.0)"),
         (1, "WRN", "Thermocouple TC-4 reading unstable"),
     ]), "", ["md_e2001_temp"]),
    ("미충진 (한글)", "미충진 트랜스퍼 압력", None, None, "", ["md_e2014_pressure"]),
    ("소켓 접촉 불량 (한글)", "소켓 접촉 불량", None, None, "", ["th_alm722_socket"]),
    ("소크 챔버 온도", "ALM-735 Soak chamber over temperature 128.0C", None, None, "", ["th_alm735_soak"]),
    ("GPIB 타임아웃", "Tester communication timeout", None, None, "", ["th_alm760_comm"]),
    ("코드 없는 증상: 진공 센서", "진공 센서 이상", None, None, "", ["da_nocode_vacsensor"]),
    ("코드 없는 증상: 볼 사이즈", "볼 사이즈 불균일", None, None, "", ["wb_nocode_ballsize"]),
    ("코드 없는 증상: 이상음", "모터 이상음", None, None, "", ["saw_nocode_noise"]),
    ("붙여 쓴 한글: 에폭시번짐", "에폭시번짐", None, None, "", ["da_nocode_epoxybleed"]),
    ("서보 알람 (코드 표기 다름)", "e1650 xy table servo alarm axis=Y code=AL.16", None, None, "", ["wb_e1650_servo"]),
    ("세타 정렬", "ALM 511 theta align fail", None, None, "", ["da_alm511_theta"]),
]


def main():
    share = os.path.join(ROOT, "share")
    logs_dir = os.path.join(ROOT, "logs")
    for d in (os.path.join(share, "cases"), logs_dir):
        if os.path.isdir(d):
            shutil.rmtree(d)
    os.makedirs(os.path.join(share, "config"), exist_ok=True)
    os.makedirs(os.path.join(share, "feedback"), exist_ok=True)
    os.makedirs(logs_dir, exist_ok=True)
    shutil.copy(os.path.join(ROOT, "..", "crates", "core", "default_patterns.toml"),
                os.path.join(share, "config", "patterns.toml"))
    open(os.path.join(share, "feedback", ".keep"), "w").close()

    ids = {}
    for c in CASES:
        when = t(c["when"])
        cid = ulid(when, c["key"])
        ids[c["key"]] = cid
        iso = when.isoformat(timespec="seconds")
        doc = {
            "id": cid, "rev": 1, "created_at": iso, "updated_at": iso, "author": c["author"],
            "equip_model": c["model"], "equip_unit": c["unit"], "process": c["process"],
            "error_codes": [x.replace("-", "").upper() for x in c["codes"]],
            "symptom": c["symptom"], "raw_log": c["raw_log"], "cause": c["cause"], "action": c["action"],
            "parts": c["parts"], "downtime_min": c["downtime"], "status": c["status"], "tags": c["tags"],
            "deleted": False,
        }
        d = os.path.join(share, "cases", f"{when:%Y}", f"{when:%m}")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, cid + ".json"), "w", encoding="utf-8", newline="\n") as f:
            f.write(json.dumps(doc, ensure_ascii=False, indent=2) + "\n")

    lines = ["# 검색 정답 세트 (samples/generate.py 가 생성)",
             "# 이 검색어·로그로 찾으면 expect 의 케이스가 상위 5위 안에 있어야 함.",
             "# 실행: cargo run -p tdfix-cli -- --share samples/share eval samples/golden.toml", ""]
    for name, query, fname, content, model, expect in GOLDEN:
        lines.append("[[case]]")
        lines.append(f"name = {json.dumps(name, ensure_ascii=False)}")
        if fname:
            with open(os.path.join(logs_dir, fname), "w", encoding="utf-8", newline="\n") as f:
                f.write(content + "\n")
            lines.append(f'query_file = "logs/{fname}"')
        else:
            lines.append("query = '''" + query + "'''")
        if model:
            lines.append(f'equip_model = "{model}"')
        lines.append("expect = [" + ", ".join(f'"{ids[k]}"' for k in expect) + "]  # " + ", ".join(expect))
        lines.append("")
    with open(os.path.join(ROOT, "golden.toml"), "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(lines))

    # 기존 조치이력 (엑셀에서 CSV 로 저장한 형태, CP949)
    hist = [
        ["발생일자", "설비", "호기", "알람코드", "현상", "원인", "조치내용", "교체부품", "비가동(분)", "상태", "조치자", "비고"],
        ["2024-03-02", "WB-A100", "3", "E1023", "본드포스 초과", "캐필러리 마모", "캐필러리 교체", "Capillary", "40", "완료", "김민수", ""],
        ["2024-03-19", "WB-A100", "1", "E1107", "와이어 피드 에러", "클램프 오염", "클램프 청소", "", "20", "완료", "박지훈", ""],
        ["2024-05-07", "DA-200", "2", "ALM-102", "진공 저하", "콜렛 막힘", "콜렛 교체", "Collet", "25", "완료", "이수진", "야간"],
        ["2024/06/11", "SAW-3", "1", "ERR-52", "블레이드 파손", "블레이드 수명", "블레이드 교체 및 셋업", "Blade", "1시간 10분", "완료", "최동현", ""],
        ["2024.07.23", "MD-50", "1", "E2001", "금형 온도 이탈", "열전대 접촉 불량", "열전대 재체결", "", "50", "완료", "박지훈", ""],
        ["2024-08-30", "TH-8", "2", "ALM-722", "오픈쇼트 불량 증가", "포고핀 마모", "포고핀 교체", "Pogo pin", "30", "완료", "김민수", ""],
        ["2024-10-15", "DA-200", "1", "", "에폭시 번짐", "큐어 대기 과다", "운영 기준 변경", "", "", "임시", "이수진", "재발 주의"],
        ["2025-01-08", "WB-A100", "4", "E1502", "PR 인식 불량", "조명 열화", "조명 교체 후 티칭", "LED ring", "1:30", "완료", "최동현", ""],
        ["2025-02-21", "SAW-3", "2", "ERR-61", "절삭수 유량 부족", "필터 막힘", "필터 교체", "Water filter", "15", "완료", "박지훈", ""],
        ["2025-04-03", "", "", "ALM-760", "테스터 통신 끊김", "케이블 불량", "GPIB 케이블 교체", "GPIB cable", "45", "완료", "이수진", "설비 누락"],
        ["2025-05-16", "MD-50", "2", "E2014", "미충진", "플런저 마모", "", "", "60", "진행중", "김민수", "조치 미기재"],
    ]
    import csv
    import io
    buf = io.StringIO()
    csv.writer(buf, lineterminator="\r\n").writerows(hist)
    with open(os.path.join(ROOT, "history.csv"), "wb") as f:
        f.write(buf.getvalue().encode("cp949"))

    print(f"케이스 {len(CASES)}건, 정답 세트 {len(GOLDEN)}건, 이력 CSV {len(hist) - 1}행 생성")


if __name__ == "__main__":
    main()
