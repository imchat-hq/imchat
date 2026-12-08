// 架构评审报告图表：全部颜色取自报告 CSS 变量
(function () {
  var style = getComputedStyle(document.documentElement);
  var accent = style.getPropertyValue('--accent').trim();
  var accent2 = style.getPropertyValue('--accent2').trim();
  var ink = style.getPropertyValue('--ink').trim();
  var muted = style.getPropertyValue('--muted').trim();
  var rule = style.getPropertyValue('--rule').trim();
  var bg2 = style.getPropertyValue('--bg2').trim();
  var bg = style.getPropertyValue('--bg').trim();
  var sevMed = style.getPropertyValue('--sev-med').trim();

  function base(el) {
    return echarts.init(el, null, { renderer: 'svg' });
  }

  var axisCommon = {
    axisLine: { lineStyle: { color: rule } },
    axisTick: { show: false },
    axisLabel: { color: muted, fontSize: 12 },
    splitLine: { lineStyle: { color: rule, type: 'dashed' } }
  };

  // --- 图 1：各领域问题严重度分布（堆叠柱状图） ---
  var el1 = document.getElementById('chart-severity');
  if (el1) {
    var chart1 = base(el1);
    chart1.setOption({
      animation: false,
      tooltip: { trigger: 'axis', appendToBody: true, axisPointer: { type: 'shadow' } },
      legend: { top: 0, textStyle: { color: ink, fontSize: 12 } },
      grid: { left: 48, right: 24, top: 44, bottom: 32 },
      xAxis: {
        type: 'category',
        data: ['架构设计', '性能', '高可用', '代码实现'],
        axisLine: axisCommon.axisLine,
        axisTick: axisCommon.axisTick,
        axisLabel: { color: ink, fontSize: 13 }
      },
      yAxis: {
        type: 'value',
        minInterval: 1,
        axisLabel: axisCommon.axisLabel,
        splitLine: axisCommon.splitLine
      },
      series: [
        {
          name: '高',
          type: 'bar',
          stack: 'total',
          barWidth: 44,
          data: [3, 1, 2, 0],
          itemStyle: { color: accent2 },
          label: { show: true, color: bg, fontSize: 12 }
        },
        {
          name: '中',
          type: 'bar',
          stack: 'total',
          data: [4, 3, 3, 4],
          itemStyle: { color: sevMed },
          label: { show: true, color: bg, fontSize: 12 }
        },
        {
          name: '低',
          type: 'bar',
          stack: 'total',
          data: [1, 1, 2, 2],
          itemStyle: { color: bg2, borderColor: muted, borderWidth: 1 },
          label: { show: true, color: ink, fontSize: 12 }
        }
      ]
    });
    window.addEventListener('resize', function () { chart1.resize(); });
  }

  // --- 图 2：架构能力雷达（当前 vs 目标） ---
  var el2 = document.getElementById('chart-radar');
  if (el2) {
    var chart2 = base(el2);
    chart2.setOption({
      animation: false,
      tooltip: { appendToBody: true },
      legend: { top: 0, textStyle: { color: ink, fontSize: 12 } },
      radar: {
        radius: '62%',
        indicator: [
          { name: '架构设计', max: 5 },
          { name: '消息可靠性', max: 5 },
          { name: '性能', max: 5 },
          { name: '高可用', max: 5 },
          { name: '安全性', max: 5 },
          { name: '可观测性', max: 5 }
        ],
        axisName: { color: ink, fontSize: 13 },
        splitLine: { lineStyle: { color: rule } },
        splitArea: { areaStyle: { color: [bg2, bg] } },
        axisLine: { lineStyle: { color: rule } }
      },
      series: [
        {
          type: 'radar',
          data: [
            {
              name: '当前',
              value: [3, 2.5, 2.5, 2, 3.5, 2],
              lineStyle: { color: accent2, width: 2 },
              itemStyle: { color: accent2 },
              areaStyle: { color: accent2, opacity: 0.12 }
            },
            {
              name: '目标（三期完成后）',
              value: [4, 4, 4, 4, 4, 4],
              lineStyle: { color: accent, width: 2, type: 'dashed' },
              itemStyle: { color: accent },
              areaStyle: { color: accent, opacity: 0.06 }
            }
          ]
        }
      ]
    });
    window.addEventListener('resize', function () { chart2.resize(); });
  }
})();
