use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoMetrica {
    Disponible,
    Calculando,
    NoDisponible,
}

#[derive(Clone, Debug, Serialize)]
pub struct Metrica<T> {
    pub valor: Option<T>,
    pub estado: EstadoMetrica,
}

impl<T> Metrica<T> {
    pub fn disponible(valor: T) -> Self {
        Self {
            valor: Some(valor),
            estado: EstadoMetrica::Disponible,
        }
    }

    pub fn calculando() -> Self {
        Self {
            valor: None,
            estado: EstadoMetrica::Calculando,
        }
    }

    pub fn no_disponible() -> Self {
        Self {
            valor: None,
            estado: EstadoMetrica::NoDisponible,
        }
    }
}
