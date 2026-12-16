#!/usr/bin/env python3
"""Generate realistic demo attachments embedded into the WebMailA core.

Outputs valid OOXML / PDF files into crates/webmail-core/assets/samples/.
Requires: python-docx openpyxl python-pptx reportlab
"""
from __future__ import annotations

import os
from pathlib import Path

from docx import Document
from docx.enum.table import WD_TABLE_ALIGNMENT
from docx.enum.text import WD_ALIGN_PARAGRAPH
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Inches, Pt, RGBColor
from openpyxl import Workbook
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter
from pptx import Presentation
from pptx.dml.color import RGBColor as PptRGB
from pptx.enum.shapes import MSO_SHAPE
from pptx.enum.text import PP_ALIGN, MSO_ANCHOR
from pptx.util import Inches as PInches, Pt as PPt
from reportlab.lib import colors
from reportlab.lib.pagesizes import A4
from reportlab.lib.styles import ParagraphStyle, getSampleStyleSheet
from reportlab.lib.units import mm
from reportlab.platypus import Paragraph, SimpleDocTemplate, Spacer, Table, TableStyle

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "crates" / "webmail-core" / "assets" / "samples"
OUT.mkdir(parents=True, exist_ok=True)

INK = "132019"
FOREST = "1E5B48"
SAGE = "DDE8DF"
IVORY = "F6F3EC"
EMBER = "F26B3A"
SAND = "E9E3D7"
MUTED = "6F766F"


def hexrgb(value: str) -> RGBColor:
    return RGBColor.from_string(value)


# ---------------------------------------------------------------------------
# DOCX helpers
# ---------------------------------------------------------------------------
def set_cell_shading(cell, hex_color: str) -> None:
    tc_pr = cell._tc.get_or_add_tcPr()
    shd = OxmlElement("w:shd")
    shd.set(qn("w:val"), "clear")
    shd.set(qn("w:color"), "auto")
    shd.set(qn("w:fill"), hex_color)
    tc_pr.append(shd)


def style_doc(doc: Document) -> None:
    section = doc.sections[0]
    section.top_margin = Inches(0.9)
    section.bottom_margin = Inches(0.9)
    section.left_margin = Inches(1.0)
    section.right_margin = Inches(1.0)
    styles = doc.styles
    normal = styles["Normal"]
    normal.font.name = "Calibri"
    normal.font.size = Pt(10.5)
    normal.font.color.rgb = hexrgb("27312B")
    normal.paragraph_format.space_after = Pt(7)
    normal.paragraph_format.line_spacing = 1.25
    for name, size, color in (("Heading 1", 20, INK), ("Heading 2", 13, FOREST), ("Heading 3", 11, INK)):
        st = styles[name]
        st.font.name = "Calibri"
        st.font.size = Pt(size)
        st.font.bold = True
        st.font.color.rgb = hexrgb(color)
        st.paragraph_format.space_before = Pt(14 if name != "Heading 1" else 0)
        st.paragraph_format.space_after = Pt(6)


def add_table(doc: Document, headers: list[str], rows: list[list[str]], widths: list[float]) -> None:
    table = doc.add_table(rows=1, cols=len(headers))
    table.alignment = WD_TABLE_ALIGNMENT.CENTER
    table.style = "Table Grid"
    hdr = table.rows[0].cells
    for i, h in enumerate(headers):
        hdr[i].text = ""
        run = hdr[i].paragraphs[0].add_run(h)
        run.bold = True
        run.font.size = Pt(9)
        run.font.color.rgb = hexrgb("FFFFFF")
        set_cell_shading(hdr[i], FOREST)
    for r_idx, row in enumerate(rows):
        cells = table.add_row().cells
        for i, val in enumerate(row):
            cells[i].text = ""
            run = cells[i].paragraphs[0].add_run(str(val))
            run.font.size = Pt(9)
            if r_idx % 2 == 1:
                set_cell_shading(cells[i], "F4F1EA")
    for row in table.rows:
        for i, w in enumerate(widths):
            row.cells[i].width = Inches(w)


def make_brand_guidelines() -> None:
    doc = Document()
    style_doc(doc)
    p = doc.add_paragraph()
    run = p.add_run("NORTHSTAR STUDIO  /  BRAND SYSTEM")
    run.font.size = Pt(8.5)
    run.font.bold = True
    run.font.color.rgb = hexrgb(EMBER)
    doc.add_heading("品牌識別規範 v3.0", level=1)
    doc.add_paragraph(
        "本文件定義 Northstar Studio 在 2027 年所使用的核心視覺語言：沉穩的森林綠、溫暖的象牙紙色，"
        "以及只用於關鍵行動的柿橙色。所有產品、簡報與對外溝通都應以此為準。"
    )
    doc.add_heading("01  色彩系統", level=2)
    add_table(
        doc,
        ["Token", "HEX", "角色", "使用比例"],
        [
            ["ink", "#132019", "主要文字、深色背景", "40%"],
            ["forest", "#1E5B48", "品牌主色、行動按鈕", "25%"],
            ["ivory", "#F6F3EC", "頁面底色", "25%"],
            ["ember", "#F26B3A", "強調、未讀提示", "8%"],
            ["sand", "#E9E3D7", "邊框、分隔線", "2%"],
        ],
        [1.3, 1.1, 2.4, 1.0],
    )
    doc.add_heading("02  字體與層級", level=2)
    for title, desc in [
        ("Display / Fraunces", "用於封面、章節標題與大型數字，字距略收，行高 1.05。"),
        ("UI / Manrope", "用於介面、按鈕與表單，中等字重 500–650，避免全大寫長句。"),
        ("Mono / JetBrains Mono", "用於程式碼、資料標籤與版本號，字級比內文小一號。"),
    ]:
        p = doc.add_paragraph(style="List Bullet")
        r = p.add_run(title + " — ")
        r.bold = True
        p.add_run(desc)
    doc.add_heading("03  版面與留白", level=2)
    doc.add_paragraph(
        "以 8pt 為基礎網格。卡片圓角 20px，控制項圓角 12px，膠囊標籤使用全圓角。"
        "任何畫面都應保留至少 32px 的呼吸空間；裝飾元素不可搶過內容本身。"
    )
    doc.add_heading("04  語氣", level=2)
    doc.add_paragraph("直接、溫和、具體。避免驚嘆號與行話；先說結論，再給理由與下一步。")
    doc.add_heading("05  待辦", level=2)
    for item in [
        "完成新版 email 簽名檔範本（負責：Maya，12/20 前）",
        "更新 App 圖示的柿橙比例，確認小尺寸辨識度",
        "整理 2027 簡報母版並上傳至共用雲端",
    ]:
        doc.add_paragraph(item, style="List Number")
    doc.save(OUT / "brand_guidelines_v3.docx")


def make_product_brief() -> None:
    doc = Document()
    style_doc(doc)
    p = doc.add_paragraph()
    run = p.add_run("PRODUCT BRIEF  /  CONFIDENTIAL")
    run.font.size = Pt(8.5)
    run.font.bold = True
    run.font.color.rgb = hexrgb(EMBER)
    doc.add_heading("WebMailA 桌面與 Web 用戶端 — 產品需求文件 v2.0", level=1)
    doc.add_paragraph(
        "一句話定位：把信箱變成一座安靜、快速、可帶著走的 Markdown 檔案庫。"
        "WebMailA 同時提供瀏覽器、Windows 與 Linux 桌面版本，所有郵件在落地時即轉換為可讀的 .md 檔。"
    )
    doc.add_heading("問題陳述", level=2)
    doc.add_paragraph(
        "現有 Webmail 在大量郵件時容易卡頓，遠端圖片與追蹤像素未經同意即載入，"
        "且郵件內容被鎖在服務商資料庫中，無法備份、搜尋或離線閱讀。"
    )
    doc.add_heading("核心目標", level=2)
    add_table(
        doc,
        ["目標", "指標", "期限"],
        [
            ["虛擬化列表", "1,000 封郵件下滾動維持 60fps", "M1"],
            ["Markdown 歸檔", "每封郵件皆有 front matter + 正文 .md", "M1"],
            ["可見區域才載入圖片", "僅渲染視窗內外 1 列範圍的圖片", "M2"],
            ["OnlyOffice 整合", "DOCX / XLSX / PPTX 可線上開啟與回存", "M2"],
            ["Docker 部署", "單一 compose 指令啟動 Web 版與文件伺服器", "M2"],
        ],
        [1.6, 3.4, 0.8],
    )
    doc.add_heading("使用者故事", level=2)
    for story in [
        "作為忙碌的使用者，我希望用格線或清單瀏覽信件，並在切換時保留閱讀位置。",
        "作為知識工作者，我希望把重要郵件以 Markdown 存進自己的資料夾，日後可直接用其他工具開啟。",
        "作為有隱私意識的使用者，我希望圖片只在我看得到時才載入，且可阻止遠端追蹤。",
        "作為團隊成員，我希望直接在信件裡用 OnlyOffice 開啟附件、編輯後自動回存。",
    ]:
        doc.add_paragraph(story, style="List Bullet")
    doc.add_heading("不在本階段範圍", level=2)
    doc.add_paragraph(
        "真實 IMAP / SMTP 同步與多帳號 OAuth 將於 M3 接入；目前以內建示範資料驗證完整互動與儲存格式。"
    )
    doc.save(OUT / "product_brief_v2.docx")


# ---------------------------------------------------------------------------
# XLSX
# ---------------------------------------------------------------------------
THIN = Side(style="thin", color="E2DCCF")
BORDER = Border(left=THIN, right=THIN, top=THIN, bottom=THIN)


def make_expenses() -> None:
    wb = Workbook()
    ws = wb.active
    ws.title = "費用明細"
    ws.sheet_view.showGridLines = False
    ws.merge_cells("A1:E1")
    ws["A1"] = "2026 年 11 月 費用明細"
    ws["A1"].font = Font(name="Calibri", size=18, bold=True, color=INK)
    ws["A2"] = "Northstar Studio · 新台幣 TWD · 製表日 2026-12-01"
    ws["A2"].font = Font(name="Calibri", size=10, color=MUTED)
    headers = ["日期", "類別", "說明", "金額 (TWD)", "支付方式"]
    for c, h in enumerate(headers, 1):
        cell = ws.cell(row=4, column=c, value=h)
        cell.font = Font(name="Calibri", size=10.5, bold=True, color="FFFFFF")
        cell.fill = PatternFill("solid", fgColor=FOREST)
        cell.alignment = Alignment(vertical="center")
        cell.border = BORDER
    ws.row_dimensions[4].height = 24
    rows = [
        ("2026-11-02", "軟體訂閱", "Figma Organization（11 月）", 14250, "公司卡"),
        ("2026-11-03", "交通", "高鐵台北—台中來回票 ×2", 2600, "公司卡"),
        ("2026-11-05", "餐飲", "團隊午餐（6 人）", 3480, "現金"),
        ("2026-11-07", "硬體", "27 吋 4K 螢幕 ×2", 31960, "匯款"),
        ("2026-11-10", "雲端服務", "Atlas Cloud 運算費", 18740, "公司卡"),
        ("2026-11-12", "印刷", "品牌手冊打樣", 5600, "公司卡"),
        ("2026-11-14", "差旅", "京都場地勘查住宿 2 晚", 14600, "公司卡"),
        ("2026-11-18", "軟體訂閱", "OnlyOffice 工作區授權", 9240, "匯款"),
        ("2026-11-21", "攝影", "產品形象照拍攝", 28000, "匯款"),
        ("2026-11-25", "餐飲", "客戶工作坊茶點", 2150, "現金"),
        ("2026-11-27", "辦公用品", "筆記本與展示耗材", 1890, "公司卡"),
        ("2026-11-28", "雲端服務", "備份儲存空間", 1840, "公司卡"),
    ]
    for r, row in enumerate(rows, 5):
        for c, val in enumerate(row, 1):
            cell = ws.cell(row=r, column=c, value=val)
            cell.font = Font(name="Calibri", size=10.5, color="27312B")
            cell.border = BORDER
            if c == 4:
                cell.number_format = '#,##0'
                cell.alignment = Alignment(horizontal="right")
            if r % 2 == 0:
                cell.fill = PatternFill("solid", fgColor="F7F4EE")
    total_row = 5 + len(rows)
    ws.cell(row=total_row, column=3, value="合計")
    ws.cell(row=total_row, column=4, value=f"=SUM(D5:D{total_row - 1})")
    for c in range(1, 6):
        cell = ws.cell(row=total_row, column=c)
        cell.font = Font(name="Calibri", size=11, bold=True, color=INK)
        cell.fill = PatternFill("solid", fgColor=SAGE)
        cell.border = BORDER
        if c == 4:
            cell.number_format = '#,##0'
            cell.alignment = Alignment(horizontal="right")
    for col, w in zip("ABCDE", (13, 13, 34, 15, 12)):
        ws.column_dimensions[col].width = w
    ws.freeze_panes = "A5"

    ws2 = wb.create_sheet("類別摘要")
    ws2.sheet_view.showGridLines = False
    ws2["A1"] = "類別摘要"
    ws2["A1"].font = Font(name="Calibri", size=16, bold=True, color=INK)
    cats = [("軟體訂閱", 23490), ("硬體", 31960), ("雲端服務", 20580), ("差旅", 14600), ("攝影", 28000), ("其他", 18820)]
    for c, h in enumerate(["類別", "金額", "佔比"], 1):
        cell = ws2.cell(row=3, column=c, value=h)
        cell.font = Font(name="Calibri", size=10.5, bold=True, color="FFFFFF")
        cell.fill = PatternFill("solid", fgColor=FOREST)
    total = sum(v for _, v in cats)
    for r, (name, val) in enumerate(cats, 4):
        ws2.cell(row=r, column=1, value=name).font = Font(name="Calibri", size=10.5)
        ws2.cell(row=r, column=2, value=val).number_format = '#,##0'
        ws2.cell(row=r, column=3, value=val / total).number_format = '0.0%'
    ws2.cell(row=10, column=1, value="總計").font = Font(bold=True)
    ws2.cell(row=10, column=2, value=total).number_format = '#,##0'
    for col, w in zip("ABC", (16, 14, 10)):
        ws2.column_dimensions[col].width = w
    wb.save(OUT / "november_expenses.xlsx")


def make_marketing_budget() -> None:
    wb = Workbook()
    ws = wb.active
    ws.title = "2027 行銷預算"
    ws.sheet_view.showGridLines = False
    ws["A1"] = "2027 年度行銷預算規劃"
    ws["A1"].font = Font(name="Calibri", size=18, bold=True, color=INK)
    ws["A2"] = "單位：新台幣 TWD｜版本 v0.9 草案"
    ws["A2"].font = Font(name="Calibri", size=10, color=MUTED)
    headers = ["季度", "品牌活動", "內容製作", "社群投放", "合計"]
    for c, h in enumerate(headers, 1):
        cell = ws.cell(row=4, column=c, value=h)
        cell.font = Font(name="Calibri", size=10.5, bold=True, color="FFFFFF")
        cell.fill = PatternFill("solid", fgColor=FOREST)
    data = [
        ("Q1", 420000, 180000, 240000),
        ("Q2", 360000, 220000, 300000),
        ("Q3", 300000, 260000, 280000),
        ("Q4", 520000, 240000, 360000),
    ]
    for r, row in enumerate(data, 5):
        ws.cell(row=r, column=1, value=row[0]).font = Font(bold=True)
        for c, val in enumerate(row[1:], 2):
            cell = ws.cell(row=r, column=c, value=val)
            cell.number_format = '#,##0'
        ws.cell(row=r, column=5, value=f"=SUM(B{r}:D{r})").number_format = '#,##0'
        ws.cell(row=r, column=5).font = Font(bold=True, color=FOREST)
    ws.cell(row=9, column=1, value="年度合計").font = Font(bold=True)
    for c in range(2, 6):
        col = get_column_letter(c)
        cell = ws.cell(row=9, column=c, value=f"=SUM({col}5:{col}8)")
        cell.number_format = '#,##0'
        cell.font = Font(bold=True)
        cell.fill = PatternFill("solid", fgColor=SAGE)
    for col, w in zip("ABCDE", (10, 18, 18, 18, 16)):
        ws.column_dimensions[col].width = w
    wb.save(OUT / "marketing_budget_2027.xlsx")


# ---------------------------------------------------------------------------
# PPTX
# ---------------------------------------------------------------------------
def add_text(slide, left, top, width, height, text, size, color, bold=False, font="Calibri", align=PP_ALIGN.LEFT):
    box = slide.shapes.add_textbox(PInches(left), PInches(top), PInches(width), PInches(height))
    tf = box.text_frame
    tf.word_wrap = True
    tf.margin_left = 0
    tf.margin_right = 0
    tf.margin_top = 0
    tf.margin_bottom = 0
    p = tf.paragraphs[0]
    p.alignment = align
    run = p.add_run()
    run.text = text
    run.font.size = PPt(size)
    run.font.bold = bold
    run.font.name = font
    run.font.color.rgb = PptRGB.from_string(color)
    return box


def add_rect(slide, left, top, width, height, color, shape=MSO_SHAPE.RECTANGLE, radius=None):
    shp = slide.shapes.add_shape(shape, PInches(left), PInches(top), PInches(width), PInches(height))
    shp.fill.solid()
    shp.fill.fore_color.rgb = PptRGB.from_string(color)
    shp.line.fill.background()
    shp.shadow.inherit = False
    if radius is not None and shape == MSO_SHAPE.ROUNDED_RECTANGLE:
        try:
            shp.adjustments[0] = radius
        except Exception:
            pass
    return shp


def make_deck() -> None:
    prs = Presentation()
    prs.slide_width = PInches(13.333)
    prs.slide_height = PInches(7.5)
    blank = prs.slide_layouts[6]

    # Slide 1 — cover
    s = prs.slides.add_slide(blank)
    add_rect(s, 0, 0, 13.333, 7.5, INK)
    add_rect(s, 9.4, -1.2, 5.2, 5.2, FOREST, MSO_SHAPE.OVAL)
    add_rect(s, 10.9, 3.7, 3.2, 3.2, EMBER, MSO_SHAPE.OVAL)
    add_rect(s, 9.1, 4.9, 2.3, 2.3, SAGE, MSO_SHAPE.OVAL)
    add_text(s, 0.9, 0.8, 6, 0.4, "NORTHSTAR STUDIO  ·  WINTER 2026", 12, EMBER, True)
    add_text(s, 0.9, 1.7, 8.4, 2.2, "Q4 設計衝刺\n回顧與下一步", 54, "F6F3EC", True, "Georgia")
    add_text(s, 0.9, 5.3, 6.8, 0.8, "從研究、設計系統到上市節奏，\n整理這一季學到的三件事。", 17, "C8D3CA")
    add_text(s, 0.9, 6.65, 6, 0.4, "2026.12.16  ·  Maya Chen  ·  Design & Product", 11, "8FA096")

    # Slide 2 — highlights
    s = prs.slides.add_slide(blank)
    add_rect(s, 0, 0, 13.333, 7.5, IVORY)
    add_text(s, 0.8, 0.55, 8, 0.4, "01  /  HIGHLIGHTS", 12, EMBER, True)
    add_text(s, 0.8, 1.05, 10, 0.8, "三個關鍵成果", 36, INK, True, "Georgia")
    cards = [
        ("01", "設計系統採用率", "87%", "較 Q3 提升 23 個百分點，核心流程已全面改用共用元件。", FOREST),
        ("02", "首次交付週期", "-38%", "從需求確認到可測試版本，中位數由 21 天縮短為 13 天。", EMBER),
        ("03", "客戶滿意度", "4.8", "5 分制，來自 14 場上市後訪談與 126 份問卷。", "2F4A3F"),
    ]
    for i, (num, title, metric, desc, color) in enumerate(cards):
        left = 0.8 + i * 4.05
        add_rect(s, left, 2.25, 3.7, 4.25, "FFFDF8", MSO_SHAPE.ROUNDED_RECTANGLE, 0.06)
        add_rect(s, left, 2.25, 3.7, 0.14, color)
        add_text(s, left + 0.32, 2.65, 1.2, 0.4, num, 13, color, True)
        add_text(s, left + 0.32, 3.08, 3.0, 0.5, title, 16, MUTED, True)
        add_text(s, left + 0.32, 3.55, 3.0, 1.0, metric, 46, INK, True, "Georgia")
        add_text(s, left + 0.32, 4.85, 3.05, 1.3, desc, 13.5, "4B544E")

    # Slide 3 — chart
    s = prs.slides.add_slide(blank)
    add_rect(s, 0, 0, 13.333, 7.5, "FFFDF8")
    add_rect(s, 0, 0, 0.28, 7.5, FOREST)
    add_text(s, 0.95, 0.55, 8, 0.4, "02  /  ADOPTION", 12, EMBER, True)
    add_text(s, 0.95, 1.05, 10, 0.8, "設計系統採用率持續攀升", 32, INK, True, "Georgia")
    months = [("7 月", 41), ("8 月", 48), ("9 月", 58), ("10 月", 69), ("11 月", 79), ("12 月", 87)]
    base_y = 6.25
    for i, (m, v) in enumerate(months):
        x = 1.15 + i * 1.1
        h = v / 100 * 3.5
        add_rect(s, x, base_y - h, 0.62, h, FOREST if v < 87 else EMBER, MSO_SHAPE.ROUNDED_RECTANGLE, 0.18)
        add_text(s, x - 0.1, base_y - h - 0.46, 0.9, 0.35, f"{v}%", 14, INK, True, align=PP_ALIGN.CENTER)
        add_text(s, x - 0.08, base_y + 0.12, 0.86, 0.3, m, 11, MUTED, align=PP_ALIGN.CENTER)
    add_rect(s, 8.6, 2.1, 3.95, 4.6, IVORY, MSO_SHAPE.ROUNDED_RECTANGLE, 0.06)
    add_text(s, 8.95, 2.45, 3.2, 0.35, "本月觀察", 12, EMBER, True)
    add_text(s, 8.95, 2.95, 3.25, 3.4, "• Checkout v3 全面改用新表單元件\n\n• 設計交付改用 token 同步，工程端不再手動對色\n\n• 仍有 13% 舊版活動頁待遷移，預計 Q1 完成", 13.5, "35413A")

    # Slide 4 — next
    s = prs.slides.add_slide(blank)
    add_rect(s, 0, 0, 13.333, 7.5, FOREST)
    add_text(s, 0.85, 0.6, 8, 0.4, "03  /  NEXT", 12, "F7B79F", True)
    add_text(s, 0.85, 1.1, 10, 0.8, "下一步：把節奏變成系統", 34, "FDFBF6", True, "Georgia")
    steps = [
        ("01", "遷移剩餘舊版頁面", "1 月底前完成 13% 活動頁與電子報模板轉換。"),
        ("02", "建立雙週設計評審", "固定在隔週三上午，讓決策留在會議室而不是私訊裡。"),
        ("03", "對外發布設計系統 2.0", "同步更新品牌規範、範例庫與開發文件。"),
    ]
    for i, (num, title, desc) in enumerate(steps):
        y = 2.55 + i * 1.32
        add_rect(s, 0.85, y, 0.68, 0.68, EMBER, MSO_SHAPE.OVAL)
        add_text(s, 0.84, y + 0.17, 0.7, 0.35, num, 13, "FFFFFF", True, align=PP_ALIGN.CENTER)
        add_text(s, 1.85, y - 0.04, 6.4, 0.45, title, 19, "FDFBF6", True)
        add_text(s, 1.85, y + 0.44, 7.0, 0.5, desc, 13.5, "C5D4CA")
    add_rect(s, 9.6, 2.3, 2.8, 4.2, "2F7360", MSO_SHAPE.ROUNDED_RECTANGLE, 0.07)
    add_text(s, 9.95, 2.65, 2.1, 0.35, "THANK YOU", 12, "F7B79F", True)
    add_text(s, 9.95, 3.2, 2.2, 2.4, "有問題，\n隨時回信。\n\nmaya@\nnorthstar.studio", 17, "FDFBF6", False, "Georgia")
    prs.save(OUT / "q4_design_review.pptx")


# ---------------------------------------------------------------------------
# PDF
# ---------------------------------------------------------------------------
def make_itinerary() -> None:
    doc = SimpleDocTemplate(
        str(OUT / "kyoto_itinerary.pdf"),
        pagesize=A4,
        leftMargin=22 * mm,
        rightMargin=22 * mm,
        topMargin=20 * mm,
        bottomMargin=18 * mm,
        title="京都五日行程",
        author="Hikari Travel",
    )
    styles = getSampleStyleSheet()
    title = ParagraphStyle("TitleX", parent=styles["Title"], fontName="Helvetica-Bold", fontSize=26, leading=32, textColor=colors.HexColor("#" + INK), alignment=0, spaceAfter=4)
    eyebrow = ParagraphStyle("Eyebrow", fontName="Helvetica-Bold", fontSize=8.5, leading=12, textColor=colors.HexColor("#" + EMBER), spaceAfter=8)
    h2 = ParagraphStyle("H2X", fontName="Helvetica-Bold", fontSize=13, leading=18, textColor=colors.HexColor("#" + FOREST), spaceBefore=12, spaceAfter=4)
    body = ParagraphStyle("BodyX", fontName="Helvetica", fontSize=9.8, leading=15, textColor=colors.HexColor("#2B342F"))
    small = ParagraphStyle("SmallX", parent=body, fontSize=8.5, textColor=colors.HexColor("#" + MUTED), leading=12)
    story = [
        Paragraph("HIKARI TRAVEL  /  WINTER KYOTO", eyebrow),
        Paragraph("京都五日慢旅", title),
        Paragraph("訂單編號 HK-2026-1218  ·  2026/12/28 – 2027/01/01  ·  2 位成人", small),
        Spacer(1, 12),
        Paragraph("這趟旅程刻意放慢節奏：每天只安排一個主要區域，保留足夠的時間散步、喝茶，以及臨時改變主意。", body),
        Spacer(1, 8),
    ]
    rows = [
        ["Day 1", "12/28 抵達 · 東山", "關西機場 → HARUKA 特急 → 京都站；傍晚散步至八坂神社與圓山公園。入住祇園町家旅館。「鴨川畔的跨年夜晚餐」19:30。"],
        ["Day 2", "12/29 嵐山 · 竹林", "清晨 7:30 出發避開人潮；竹林小徑、天龍寺庭園、渡月橋。午餐：湯豆腐「松正」。午後自由活動。"],
        ["Day 3", "12/30 金閣寺 · 北山", "上午金閣寺，午后前往大德寺塔頭高桐院。傍晚回程至河原町市場買伴手禮。"],
        ["Day 4", "12/31 伏見 · 跨年", "伏見稻荷大社千本鳥居（建議 8 點前抵達）。晚上於知恩院聽除夕鐘聲，回旅館享用跨年蕎麥麵。"],
        ["Day 5", "01/01 初詣 · 回程", "清晨至下鴨神社初詣，11:00 退房。14:20 關西機場起飛，16:45 抵達台北。"],
    ]
    data = [[Paragraph(f"<b>{a}</b><br/><font color='#{MUTED}'>{b}</font>", body), Paragraph(c, body)] for a, b, c in rows]
    table = Table(data, colWidths=[38 * mm, 128 * mm])
    table.setStyle(
        TableStyle(
            [
                ("VALIGN", (0, 0), (-1, -1), "TOP"),
                ("BACKGROUND", (0, 0), (0, -1), colors.HexColor("#F1EEE6")),
                ("LINEBELOW", (0, 0), (-1, -1), 0.6, colors.HexColor("#DCD5C7")),
                ("TOPPADDING", (0, 0), (-1, -1), 9),
                ("BOTTOMPADDING", (0, 0), (-1, -1), 9),
                ("LEFTPADDING", (0, 0), (-1, -1), 8),
                ("RIGHTPADDING", (0, 0), (-1, -1), 8),
                ("BOX", (0, 0), (-1, -1), 0.6, colors.HexColor("#DCD5C7")),
            ]
        )
    )
    story += [Paragraph("每日行程", h2), table, Spacer(1, 10), Paragraph("實用資訊", h2)]
    info = [
        ["住宿", "祇園 町家旅館「白川」 · 含早餐 · 距離祇園四條站步行 6 分鐘"],
        ["交通", "ICOCA & HARUKA 套票已包含於訂單；市內移動以巴士一日券為主"],
        ["緊急聯絡", "Hikari Travel 24 小時中文專線 +886 2 5550 0188（訂單編號報到）"],
        ["取消政策", "出發前 14 日可免費取消；12/20 後取消收取 50% 費用"],
    ]
    t2 = Table([[Paragraph(f"<b>{a}</b>", body), Paragraph(b, body)] for a, b in info], colWidths=[30 * mm, 136 * mm])
    t2.setStyle(
        TableStyle(
            [
                ("VALIGN", (0, 0), (-1, -1), "TOP"),
                ("LINEBELOW", (0, 0), (-1, -1), 0.4, colors.HexColor("#E7E1D5")),
                ("TOPPADDING", (0, 0), (-1, -1), 5),
                ("BOTTOMPADDING", (0, 0), (-1, -1), 5),
                ("LEFTPADDING", (0, 0), (-1, -1), 0),
            ]
        )
    )
    story += [t2, Spacer(1, 12), Paragraph("此文件由 WebMailA 示範資料產生，僅供介面展示。", small)]
    doc.build(story)


def make_text_assets() -> None:
    (OUT / "sprint_notes.md").write_text(
        """# Sprint 24 — 設計衝刺筆記

> 期間：2026-12-01 ~ 2026-12-12 · 主持人：Maya Chen

## 本輪目標
- 完成 Checkout v3 的表單與錯誤狀態
- 設計系統 token 與工程端同步
- 決定 2027 品牌攝影方向

## 決策
1. **表單錯誤訊息改為行內顯示**，不再使用頂部 toast，降低使用者漏看機率。
2. 柿橙色 `#F26B3A` 只保留給「未讀 / 需要行動」的提示，不用於一般裝飾。
3. 行動版結帳流程由四步縮減為三步，地址與付款合併於同一頁。

## 待辦
- [ ] 補齊錯誤狀態的無障礙標籤（Maya）
- [ ] 與 Lucas 對齊 token 命名（Hana）
- [ ] 整理上市簡報（Alex）
""",
        encoding="utf-8",
    )
    (OUT / "brand_tokens.csv").write_text(
        "token,value,role\ncolor.ink,#132019,Primary text\ncolor.forest,#1E5B48,Brand primary\ncolor.ivory,#F6F3EC,Canvas\ncolor.ember,#F26B3A,Accent\ncolor.sand,#E9E3D7,Border\nradius.card,20px,Card\nradius.control,12px,Control\nspace.unit,8px,Spacing base\n",
        encoding="utf-8",
    )
    (OUT / "press_kit.txt").write_text(
        "NORTHSTAR STUDIO — PRESS KIT 2027\n\n"
        "關於我們\nNorthstar Studio 是一間位於台北與京都的獨立產品設計工作室，專注於金融科技、旅遊與永續消費領域。\n\n"
        "品牌素材\n- Logo（SVG / PNG）：共用雲端 /brand/logo\n- 品牌規範：見附件 brand_guidelines_v3.docx\n- 產品截圖：共用雲端 /brand/screens\n\n"
        "媒體聯絡\npress@northstar.studio\n",
        encoding="utf-8",
    )


if __name__ == "__main__":
    make_brand_guidelines()
    make_product_brief()
    make_expenses()
    make_marketing_budget()
    make_deck()
    make_itinerary()
    make_text_assets()
    for p in sorted(OUT.iterdir()):
        print(f"{p.name:32s} {p.stat().st_size:>9,d} bytes")
