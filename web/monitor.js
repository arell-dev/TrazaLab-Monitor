const intervaloConsultaMs = 5000;
const selectores = {
  estado: document.getElementById("estado-conexion"),
  textoConexion: document.getElementById("texto-conexion"),
  nombreEquipo: document.getElementById("nombre-equipo"),
  sistemaEquipo: document.getElementById("sistema-equipo"),
  procesadores: document.getElementById("procesadores-equipo"),
  pid: document.getElementById("pid-agente"),
  numeroPid: document.getElementById("numero-pid"),
  marcaTiempo: document.getElementById("marca-tiempo"),
  equipoCpu: document.getElementById("equipo-cpu"),
  equipoGpu: document.getElementById("equipo-gpu"),
  equipoRam: document.getElementById("equipo-ram"),
  detalleRam: document.getElementById("detalle-ram"),
  equipoDisco: document.getElementById("equipo-disco"),
  equipoRed: document.getElementById("equipo-red"),
  agenteCpu: document.getElementById("agente-cpu"),
  agenteGpu: document.getElementById("agente-gpu"),
  agenteRam: document.getElementById("agente-ram"),
  agenteIo: document.getElementById("agente-io"),
};

let temporizador = null;
let consultaEnCurso = false;

function formatearPorcentaje(metrica) {
  if (metrica?.estado !== "disponible" || !Number.isFinite(metrica.valor)) {
    return textoEstado(metrica);
  }

  return `${metrica.valor.toFixed(1)} %`;
}

function formatearMegabytesPorSegundo(metrica) {
  if (metrica?.estado !== "disponible" || !Number.isFinite(metrica.valor)) {
    return textoEstado(metrica);
  }

  return `${(metrica.valor / 1000000).toFixed(2)}`;
}

function textoEstado(metrica) {
  if (metrica?.estado === "calculando") {
    return "Calculando";
  }

  if (metrica?.estado === "no_disponible") {
    return "No disponible";
  }

  return "Esperando muestra";
}

function formatearMemoria(metrica) {
  if (metrica?.estado !== "disponible" || !Number.isFinite(metrica.valor)) {
    return { valor: textoEstado(metrica), detalle: "Memoria residente" };
  }

  return {
    valor: formatearBytes(metrica.valor),
    detalle: "Memoria residente del proceso",
  };
}

function formatearBytes(bytes) {
  const gibibytes = bytes / 1073741824;
  const etiqueta = gibibytes >= 1 ? "GiB" : "MiB";
  const valor = gibibytes >= 1 ? gibibytes : bytes / 1048576;
  return `${valor.toFixed(2)} ${etiqueta}`;
}

function formatearPar(lectura, escritura) {
  return `${formatearMegabytesPorSegundo(lectura)} / ${formatearMegabytesPorSegundo(escritura)}`;
}

function formatearHora(timestamp) {
  const fecha = new Date(Number(timestamp));
  if (Number.isNaN(fecha.getTime())) {
    return "Fecha de muestra no disponible";
  }

  return `Actualizado ${new Intl.DateTimeFormat("es-PE", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  }).format(fecha)}`;
}

function mostrarMuestra(muestra) {
  const equipo = muestra.equipo;
  const agente = muestra.agente;
  const memoriaEquipo = equipo.memoria;
  const memoriaAgente = formatearMemoria(agente.memoria_residente_bytes);

  selectores.nombreEquipo.textContent = equipo.nombre;
  selectores.sistemaEquipo.textContent = `${equipo.sistema_operativo} · ${equipo.arquitectura}`;
  selectores.procesadores.textContent = String(equipo.procesadores_logicos);
  selectores.pid.textContent = String(agente.pid);
  selectores.numeroPid.textContent = String(agente.pid);
  selectores.marcaTiempo.textContent = formatearHora(muestra.observada_en_unix_ms);
  selectores.equipoCpu.textContent = formatearPorcentaje(equipo.cpu_porcentaje);
  selectores.equipoGpu.textContent = formatearPorcentaje(equipo.gpu_porcentaje);
  selectores.equipoRam.textContent = memoriaEquipo.estado === "disponible"
    ? `${memoriaEquipo.valor.uso_porcentaje.toFixed(1)} %`
    : textoEstado(memoriaEquipo);

  if (memoriaEquipo.estado === "disponible") {
    const usada = formatearBytes(memoriaEquipo.valor.usada_bytes);
    const total = formatearBytes(memoriaEquipo.valor.total_bytes);
    selectores.detalleRam.textContent = `${usada} usados de ${total}`;
  } else {
    selectores.detalleRam.textContent = "Uso de memoria";
  }

  selectores.equipoDisco.textContent = formatearPar(
    equipo.disco.lectura_bytes_por_segundo,
    equipo.disco.escritura_bytes_por_segundo,
  );
  selectores.equipoRed.textContent = formatearPar(
    equipo.red.lectura_bytes_por_segundo,
    equipo.red.escritura_bytes_por_segundo,
  );
  selectores.agenteCpu.textContent = formatearPorcentaje(agente.cpu_porcentaje);
  selectores.agenteGpu.textContent = formatearPorcentaje(agente.gpu_porcentaje);
  selectores.agenteRam.textContent = memoriaAgente.valor;
  selectores.agenteIo.textContent = formatearPar(
    agente.lectura_bytes_por_segundo,
    agente.escritura_bytes_por_segundo,
  );
}

function marcarConexion(conectado, mensaje) {
  selectores.estado.dataset.conectado = String(conectado);
  selectores.textoConexion.textContent = mensaje;
}

async function consultarMuestra() {
  if (consultaEnCurso || document.visibilityState !== "visible") {
    return;
  }

  consultaEnCurso = true;
  try {
    const respuesta = await fetch("/api/v1/muestra", {
      headers: { Accept: "application/json" },
      cache: "no-store",
    });

    if (!respuesta.ok) {
      throw new Error(`El agente respondió con el estado ${respuesta.status}.`);
    }

    const muestra = await respuesta.json();
    mostrarMuestra(muestra);
    marcarConexion(true, "Recolector activo en este equipo");
  } catch (error) {
    marcarConexion(false, "No se pudo consultar el recolector local");
  } finally {
    consultaEnCurso = false;
    if (document.visibilityState === "visible") {
      temporizador = window.setTimeout(consultarMuestra, intervaloConsultaMs);
    }
  }
}

document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden") {
    window.clearTimeout(temporizador);
    temporizador = null;
    return;
  }

  if (!consultaEnCurso) {
    window.clearTimeout(temporizador);
    temporizador = null;
    void consultarMuestra();
  }
});

void consultarMuestra();
