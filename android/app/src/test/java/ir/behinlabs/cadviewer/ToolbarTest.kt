package ir.behinlabs.cadviewer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ToolbarTest {
    private val plan = ToolContext(
        ready = true, is3d = false, gpu = true, measuring = false, measuringArea = false, identifying = false,
        wireframe = false, isolated = false, hasSelection = false,
    )

    private fun List<ToolState>.of(id: ToolId) = first { it.id == id }

    @Test fun everyToolIsInItsCategoryAndEveryCategoryIsShown() {
        val tools = toolStates(plan.copy(is3d = true, hasPoints = true))
        assertEquals(ToolId.entries.toSet(), tools.map { it.id }.toSet())
        assertEquals(ToolCategory.entries, categories(tools))
    }

    @Test fun pointsAreAlwaysOfferedSoImportIsReachable() {
        for (hasPoints in listOf(false, true)) {
            val tool = toolStates(plan.copy(hasPoints = hasPoints)).of(ToolId.Points)
            assertTrue(tool.enabled)
            assertNull(tool.active)
            assertEquals(ToolCategory.Survey, tool.id.category)
        }
        assertFalse(toolStates(plan.copy(ready = false)).of(ToolId.Points).enabled)
    }

    @Test fun theMapToolIsAlwaysOfferedAndItsSheetExplains() {
        // No coordinate system, or a paper layout: the sheet explains instead
        // of the button being greyed out.
        assertTrue(toolStates(plan).of(ToolId.Basemap).enabled)
        assertTrue(toolStates(plan.copy(model = false)).of(ToolId.Basemap).enabled)
        // The mode dot still follows the map being on.
        assertEquals(true, toolStates(plan.copy(basemapOn = true)).of(ToolId.Basemap).active)
        assertEquals(false, toolStates(plan).of(ToolId.Basemap).active)
        // Not while a drawing is still being read.
        assertFalse(toolStates(plan.copy(ready = false)).of(ToolId.Basemap).enabled)
    }

    @Test fun theAngleToolIsOnlyOnWhileMeasuringAnAngle() {
        val dist = toolStates(plan.copy(measuring = true))
        assertEquals(false, dist.of(ToolId.Angle).active)
        val ang = toolStates(plan.copy(measuring = true, measuringAngle = true))
        assertEquals(true, ang.of(ToolId.Angle).active)
        assertEquals(false, ang.of(ToolId.Distance).active)
        assertEquals(ToolCategory.Measure, ToolId.Angle.category)
    }

    @Test fun deselectAndSelectionInfoNeedASelectionButDrawingInfoDoesNot() {
        val none = toolStates(plan)
        assertFalse(none.of(ToolId.Deselect).enabled)
        assertFalse(none.of(ToolId.SelectionInfo).enabled)
        assertTrue(none.of(ToolId.DrawingInfo).enabled)
        val picked = toolStates(plan.copy(hasSelection = true))
        assertTrue(picked.of(ToolId.Deselect).enabled)
        assertTrue(picked.of(ToolId.SelectionInfo).enabled)
        assertEquals(ToolCategory.Select, ToolId.Deselect.category)
        assertEquals(ToolCategory.Select, ToolId.SelectionInfo.category)
        assertEquals(ToolCategory.File, ToolId.DrawingInfo.category)
    }

    @Test fun aPlanHasNoThreeDTools() {
        val ids = toolStates(plan).map { it.id }
        assertFalse(ToolId.Section in ids)
        assertFalse(ToolId.Wireframe in ids)
    }

    @Test fun sectionNeedsTheGpu() {
        assertFalse(toolStates(plan.copy(is3d = true, gpu = false)).of(ToolId.Section).enabled)
        assertTrue(toolStates(plan.copy(is3d = true)).of(ToolId.Section).enabled)
    }

    @Test fun modesReportWhetherTheyAreOn() {
        val tools = toolStates(plan.copy(measuring = true))
        assertEquals(true, tools.of(ToolId.Distance).active)
        assertEquals(false, tools.of(ToolId.IdPoint).active)
        assertNull(tools.of(ToolId.Layers).active)
        assertTrue(ToolCategory.Measure.hasActive(tools))
        assertFalse(ToolCategory.View.hasActive(tools))
    }

    @Test fun distanceAndAreaAreOneModeEach() {
        val area = toolStates(plan.copy(measuring = true, measuringArea = true))
        assertEquals(true, area.of(ToolId.Area).active)
        assertEquals(false, area.of(ToolId.Distance).active)
        val distance = toolStates(plan.copy(measuring = true))
        assertEquals(false, distance.of(ToolId.Area).active)
        assertEquals(true, distance.of(ToolId.Distance).active)
        // Snaps is a setting, not a mode.
        assertNull(distance.of(ToolId.Snaps).active)
    }

    @Test fun selectionToolsFollowTheSelectionAndIsolation() {
        val none = toolStates(plan)
        assertFalse(none.of(ToolId.Isolate).enabled)
        assertFalse(none.of(ToolId.ShowAll).enabled)
        val picked = toolStates(plan.copy(hasSelection = true))
        assertTrue(picked.of(ToolId.Isolate).enabled)
        assertTrue(picked.of(ToolId.Hide).enabled)
        val isolated = toolStates(plan.copy(hasSelection = true, isolated = true))
        assertFalse(isolated.of(ToolId.Isolate).enabled)
        assertTrue(isolated.of(ToolId.ShowAll).enabled)
    }

    @Test fun nothingRunsWhileLoading() {
        assertTrue(toolStates(plan.copy(ready = false)).none { it.enabled })
    }

    @Test fun positionToolsFollowThePosition() {
        val off = toolStates(plan)
        assertTrue(off.of(ToolId.Position).enabled)
        assertEquals(false, off.of(ToolId.Position).active)
        assertFalse(off.of(ToolId.Follow).enabled)
        assertFalse(off.of(ToolId.HeadingUp).enabled)
        assertFalse(off.of(ToolId.RecordPoint).enabled)
        assertTrue(off.of(ToolId.Stakeout).enabled)
        val waiting = toolStates(plan.copy(positionOn = true, following = true))
        assertTrue(waiting.of(ToolId.Follow).enabled)
        assertEquals(true, waiting.of(ToolId.Follow).active)
        // Nothing to record before the position is on the drawing.
        assertFalse(waiting.of(ToolId.RecordPoint).enabled)
        assertTrue(toolStates(plan.copy(positionOn = true, located = true)).of(ToolId.RecordPoint).enabled)
        assertTrue(ToolCategory.Survey.hasActive(waiting))
    }

    @Test fun positionToolsAreForTheModelOnly() {
        val sheet = toolStates(plan.copy(model = false, positionOn = true, located = true))
        for (id in listOf(ToolId.Position, ToolId.Follow, ToolId.HeadingUp, ToolId.Stakeout, ToolId.RecordPoint)) {
            assertFalse(id.name, sheet.of(id).enabled)
        }
        // A drawing with heights (contours) still gets them.
        assertTrue(toolStates(plan.copy(is3d = true)).of(ToolId.Position).enabled)
    }

    @Test fun theFileMenuOpensAndClosesDrawings() {
        val tools = toolStates(plan)
        for (id in listOf(ToolId.OpenFile, ToolId.CloseFile)) {
            assertEquals(ToolCategory.File, id.category)
            assertTrue(id.name, tools.of(id).enabled)
            assertNull(id.name, tools.of(id).active)
        }
        // Not while a drawing is still being read.
        val loading = toolStates(plan.copy(ready = false))
        assertFalse(loading.of(ToolId.OpenFile).enabled)
        assertFalse(loading.of(ToolId.CloseFile).enabled)
    }

    @Test fun panelColumnsBalanceTheRows() {
        // A phone (~360 dp of panel) fits 4: 5 tools make 3 + 2, 8 make 4 + 4.
        assertEquals(3, panelColumns(5, 360f))
        assertEquals(4, panelColumns(8, 360f))
        assertEquals(4, panelColumns(4, 360f))
        // A narrow screen fits fewer; a wide one is capped.
        assertEquals(2, panelColumns(4, 160f))
        assertEquals(ToolPanelMaxColumns, panelColumns(12, 2000f))
        assertEquals(5, panelColumns(5, 2000f))
        // Degenerate inputs still give a usable grid.
        assertEquals(1, panelColumns(0, 360f))
        assertEquals(1, panelColumns(3, 10f))
    }

    @Test fun panelColumnsNeverLeaveAnEmptyRowOrColumn() {
        for (count in 1..30) for (width in listOf(100f, 240f, 360f, 600f, 1200f)) {
            val cols = panelColumns(count, width)
            val rows = (count + cols - 1) / cols
            assertTrue("$count tools in $width dp: $cols columns", cols in 1..ToolPanelMaxColumns)
            assertTrue("$count tools in $width dp: last row empty", count > (rows - 1) * cols)
            assertTrue("$count tools in $width dp: more columns than tools", cols <= count)
        }
    }

    @Test fun categoryTabsShareTheWidthOrScroll() {
        assertEquals(72f, categoryTabWidth(5, 360f))
        assertEquals(CategoryTabMaxDp, categoryTabWidth(5, 1200f))
        assertNull(categoryTabWidth(5, 280f))
        assertNull(categoryTabWidth(0, 360f))
    }
}
